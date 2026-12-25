// SPA tests: the polish passes' finishing touches across lists, charts, cards, the palette, the bell, the audit log and forms.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { NO_ACTORS, RECORD_ACTIONS, auditPage, countOf, governance, inbox, incidental, isCount, listBody, mount, named, page, shellRead, sleep, test, testUrl } from './harness.mjs'
import { actionEntry, addFilter, article, auditRow, auditRows, bare, cacheApi, chartData, completed, field, fieldLinks, filterPanel, fmt, isRows, layOutCharts, linkManifest, linkedRows, listPage, lists, m10Manifest, m11Names, m11Schema, m12Manifest, m16Manifest, m16Record, m27Item, m27Page, m27Slot, m32Dialog, m32DialogButton, m32ModalApp, m32Until, m9Manifest, manifest, notice, panelButton, popTo, press, recordReply, rowText, rows3, series, shellFirst, tile, valueCard, waitFor, walkTip, widgetItem, widgetSlot, withCount, withDashboard } from './fixtures.mjs'

test('polish: a soft-deleting list hides its deletion column until the trash is shown', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { show_in_list: true }), field('deleted_at', { type: 'string', format: 'date-time', title: 'Deleted at' }, { show_in_list: true, writable: false })] })
  schema.resources[0].title_field = 'title'
  schema.resources[0].soft_delete_field = 'deleted_at'
  schema.resources[0].abilities = { ...schema.resources[0].abilities, delete: true, soft_delete: true }
  schema.resources[0].list_query = { trashed: { enum: ['with', 'only'] } }
  schema.resources[0].actions = [actionEntry({ name: '@restore', label: 'Restore', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } })]
  const app = await mount('/resources/articles', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles?') || path === '/resources/articles'
      ? { body: { data: [{ id: 1, title: 'Row', deleted_at: path.includes('trashed=only') ? '2026-12-01T00:00:00Z' : null }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...(path.includes('trashed=only') ? { trashed: [1] } : {}) } }
      : { body: { data: {} } })
  const heads = () => app.$$('thead th').map((th) => th.textContent.trim())
  assert.ok(heads().includes('title') && !heads().includes('Deleted at'), `a live list has no always-empty column: ${heads()}`)
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Deleted'))
  await waitFor(() => heads().includes('Deleted at'))
})

test('polish: a chart tip stands on the roomier side of its column', async () => {
  const categories = ['2026-12-01', '2026-12-02', '2026-12-03', '2026-12-04', '2026-12-05', '2026-12-06']
  const data = chartData({ chart: 'bar', categories, series: [series('orders', 'Orders', [3, 5, 4, 6, 2, 7])], total: 27 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })), { before: layOutCharts })
  const { seen } = await walkTip(app, 'mix', categories.length)
  assert.equal(seen[0].side, 'right', 'right of a column in the left half')
  assert.equal(seen.at(-1).side, 'left', 'left of one in the right half, over the columns already passed')
  assert.equal(seen.slice(1).filter((spot, index) => spot.side !== seen[index].side).length, 1, `one turn, mid-plot: ${seen.map((spot) => spot.side)}`)
})

test('polish: a running week ends its line in a dashed step, and its tip says the figure is so far', async () => {
  const day = (offset) => new Date(Date.now() - offset * 86_400_000).toISOString().slice(0, 10)
  const categories = [day(16), day(9), day(2)]
  const data = chartData({ x: { type: 'date', bucket: 'week' }, categories, series: [series('revenue', 'Revenue', [900, 950, 200])], total: 2050 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('weekly', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('weekly', data) } })), { before: layOutCharts })
  const { seen } = await walkTip(app, 'weekly', categories.length)
  assert.match(seen.at(-1).label, /so far/, 'the running week says it is a part')
  assert.ok(seen.slice(0, -1).every((spot) => !/so far/.test(spot.label)), 'finished weeks do not')
  const dashed = app.$$('[data-slot="weekly"] .ts-chart__marks path').filter((path) => path.getAttribute('stroke-dasharray') === '3 3')
  assert.equal(dashed.length, 1, 'one dashed step into the running week')
  // A finished week ends its line as drawn.
  const old = chartData({ x: { type: 'date', bucket: 'week' }, categories: ['2026-01-05', '2026-01-12', '2026-01-19'], series: [series('revenue', 'Revenue', [900, 950, 200])], total: 2050 })
  const past = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('weekly', old) } })), { before: layOutCharts })
  assert.equal(past.$$('[data-slot="weekly"] .ts-chart__marks path').filter((path) => path.getAttribute('stroke-dasharray') === '3 3').length, 0)
})

test('polish: with a second axis each axis is labelled with its series, and the hairline is crisp', async () => {
  const table = {
    kind: 'table',
    columns: [
      { key: 'day', label: 'Day', cell: { type: 'date' } },
      { key: 'revenue', label: 'Revenue', cell: { type: 'number', format: fmt.number() } },
      { key: 'orders', label: 'Orders', cell: { type: 'number', format: fmt.number() } },
    ],
    rows: [['2026-12-01', 300, 3], ['2026-12-02', 500, 5], ['2026-12-03', 400, 4]],
    chart: { kind: 'bars', x: 'day', series: ['revenue'], right_y: 'orders', stacked: false, picker: [] }, empty_text: null,
  }
  const app = await mount('/pages/ops', m27Page([m27Slot('report')]), (method, path) => (path.startsWith('/pages/ops/items/report') ? { body: m27Item('report', table) } : incidental(method, path)), { before: layOutCharts })
  const rotated = app.$$('[data-slot="report"] svg text').filter((text) => /rotate/.test(text.getAttribute('transform') ?? '')).map((text) => text.textContent)
  assert.deepEqual(rotated.sort(), ['Orders', 'Revenue'], `both axes say whose they are: ${rotated}`)
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.chart-view \.ts-chart__crosshair-rule\{shape-rendering:crispedges\}/i)
})

test('polish: a value card\'s tone dot leads its caption, and a fixed range reads in the caption', async () => {
  const schema = withDashboard(m10Manifest(), [
    widgetSlot('waiting', 'value', { ranges: ['all'], range: 'all' }),
    widgetSlot('bare', 'value'),
  ])
  const app = await mount('/', schema, shellFirst((_, path) => ({
    body: { data: path.includes('waiting') ? widgetItem('waiting', valueCard(5, { label: 'Waiting for an admin', tone: 'warning' }), { ranges: ['all'], range: 'all' }) : widgetItem('bare', valueCard(2, { tone: 'warning' })) },
  })))
  const caption = app.$('[data-slot="waiting"] [data-caption]')
  assert.ok(caption, 'a caption line')
  assert.equal(caption.textContent, 'Waiting for an admin · all time', 'the range is part of the caption')
  assert.equal(caption.querySelector('[role=img]')?.getAttribute('aria-label'), 'Needs attention', 'the dot leads the words it is about')
  assert.equal(app.$$('[data-slot="waiting"] span').filter((span) => span.textContent === 'all time').length, 0, 'not again at the right')
  assert.equal(app.$('[data-slot="waiting"] p')?.parentElement?.querySelector('[role=img]'), null, 'no dot beside the title')
  assert.equal(app.$('[data-slot="bare"] [data-caption]').textContent, 'Needs attention', 'without words, the dot says its own name')
})

test('polish: the audit log names files, queued runs, cancels, approvals and notifications in words', async () => {
  const rows = [
    auditRow({ id: 'f1', event: 'file.uploaded', after: { field: 'title', code: 'c1' }, before: null }),
    auditRow({ id: 'f2', event: 'file.downloaded', after: { via: 'approval_input' }, before: null }),
    auditRow({ id: 'q1', event: 'action.queued', action_name: 'publish', outcome: 'queued', before: { target_count: 2 }, after: null }),
    auditRow({ id: 'c1', event: 'run.cancelled', action_name: 'publish', outcome: 'denied', before: null, after: null }),
    auditRow({ id: 'a1', event: 'approval.approved', action_name: 'publish', actor_id: 'user:1', actor_kind: 'human', approved_by_id: 'user:1', requested_by_id: 'agent:9', requested_by_kind: 'agent', before: null, after: { run_id: 'r1' } }),
    auditRow({ id: 'n1', event: 'notification.sent', before: null, after: null }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: rows.length, actors: m11Names } } : incidental(method, path)))
  const text = app.$('main').textContent
  for (const raw of ['file.uploaded', 'file.downloaded', 'action.queued', 'run.cancelled', 'approval.approved', 'notification.sent']) assert.ok(!text.includes(raw), `no raw ${raw}`)
  for (const words of [/moderator uploaded a file to title/i, /moderator downloaded a file/, /moderator queued Publish/, /moderator was refused cancelling Publish/, /Ada Admin approved Publish/, /moderator sent a notification/]) assert.match(text, words)
})

test('polish: the palette shows a long match around the typed words, and its keys', async () => {
  const body = 'Customer called twice about the delivery window; please proofread the apology letter before it goes out on Friday morning with the refund details.'
  const app = await mount('/', m10Manifest(), (method, path) =>
    path.startsWith('/search') ? { body: { data: [{ resource: 'articles', id: 7, title: body, subtitle: null }] } } : incidental(method, path))
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  await app.type(app.$('input[role=combobox]'), 'proofread')
  await sleep(400)
  const option = app.$$('[role=option]').find((candidate) => candidate.textContent.includes('proofread'))
  assert.ok(option, 'the record is offered')
  const shown = option.textContent
  assert.ok(shown.startsWith('…') && shown.length < body.length, `a window around the match: ${shown}`)
  assert.match(shown, /^… ?[A-Za-z]/, 'it starts on a whole word')
  assert.ok(!/\b(?:ustomer|alled|bout)\b/.test(shown), 'no word is cut at its start')
  assert.deepEqual([...option.querySelectorAll('mark[data-match]')].map((mark) => mark.textContent), ['proofread'])
  const keys = app.$('[data-palette-keys]')
  assert.ok(keys, 'the keys under the list')
  for (const word of ['to move', 'to open', 'new tab', 'Esc', 'to close']) assert.ok(keys.textContent.includes(word), `${word} in ${keys.textContent}`)
})

test('polish: the bell says how many notices wait below, and fades the cut one', async () => {
  const newest = Array.from({ length: 6 }, (_, index) => notice(`n${index + 1}`, { read: true }))
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 0 }) }
    if (path === '/notifications?limit=20') return { body: { data: newest, has_more: false, actors: NO_ACTORS } }
    return incidental(method, path)
  }, { before: (window) => {
    // The list box is 320 px tall; each notice is 80 px, one under the other.
    window.HTMLElement.prototype.getBoundingClientRect = function () {
      const at = this.hasAttribute('data-notice') ? [...this.parentElement.children].filter((child) => child.hasAttribute('data-notice')).indexOf(this) : -1
      const [top, height] = at >= 0 ? [at * 80, 80] : this.hasAttribute('data-notices') ? [0, 320] : [0, 0]
      return { top, bottom: top + height, left: 0, right: 300, width: 300, height, x: 0, y: top, toJSON() {} }
    }
  } })
  await app.click(app.$('[data-header-slot="bell"] button'))
  await waitFor(() => app.$$('[data-notice]').length === 6)
  await waitFor(() => app.$('[data-notices-more]')?.textContent.includes('2 more below'))
  assert.equal(app.$('[data-notices-more]').getAttribute('aria-hidden'), null, 'the count is read out')
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.notice-scroll\[data-fade-end\]\{[^}]*mask-image:linear-gradient/)
})

test('polish: a phone shows the dashboard\'s first screens and folds the rest behind one button', async () => {
  const items = Array.from({ length: 24 }, (_, index) => widgetSlot(`v${index}`, 'value'))
  const schema = withDashboard(m10Manifest(), items)
  const api = shellFirst((_, path) => ({ body: { data: widgetItem(path.split('/').pop(), valueCard(1)) } }))
  const app = await mount('/', schema, api, { before: (window) => {
    window.matchMedia = (query) => ({ matches: query === '(max-width: 39.999rem)', addEventListener() {}, removeEventListener() {} })
  } })
  assert.equal(app.$$('[data-slot]').length, 18, 'eighteen board rows of cards')
  const button = app.$('[data-insights]')
  assert.equal(button.textContent, 'Show 6 more insights')
  assert.equal(button.getAttribute('aria-expanded'), 'false')
  await app.click(button)
  assert.equal(app.$$('[data-slot]').length, 24, 'the rest unfold')
  assert.equal(app.$('[data-insights]').textContent, 'Hide insights')
  const wide = await mount('/', schema, api)
  assert.equal(wide.$$('[data-slot]').length, 24, 'a wider screen shows the whole board')
  assert.equal(wide.$('[data-insights]'), null)
})

test('polish: an amount field wears its currency and fills in the cents when left', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('price', { type: 'string', format: 'decimal', title: 'Price' }, { kind: 'decimal', display: { type: 'currency', code: 'EUR', minor_units: false } })] })
  const app = await mount('/resources/articles/new', schema, (method, path) => incidental(method, path))
  const input = app.$('input[inputmode=decimal]')
  assert.ok(input, 'a decimal input')
  assert.equal(input.parentElement.querySelector('[data-currency]')?.textContent, '€', 'the symbol beside the amount')
  await app.type(input, '12.5')
  input.dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  await sleep(30)
  assert.equal(app.$('input[inputmode=decimal]').value, '12.50', 'two decimals once left')
  await app.type(app.$('input[inputmode=decimal]'), '12.345')
  app.$('input[inputmode=decimal]').dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  await sleep(30)
  assert.equal(app.$('input[inputmode=decimal]').value, '12.345', 'never rounded')
})

test('polish: on a phone the audit card puts who and when under what happened', async () => {
  const audit = {
    kind: 'table',
    columns: [
      { key: 'when', label: 'When', cell: { type: 'instant' } },
      { key: 'actor', label: 'Actor', cell: { type: 'actor' } },
      { key: 'event', label: 'Event', cell: { type: 'text' } },
      { key: 'outcome', label: 'Outcome', cell: { type: 'badge', tones: [['ok', 'positive']] } },
    ],
    rows: [[new Date(Date.now() - 3_600_000).toISOString(), { kind: 'human', id: 'user:1' }, 'Changed', 'ok']],
    empty_text: null,
  }
  const natural = { When: 170, Actor: 150, Event: 140, Outcome: 90 }
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('audit', 'table')]), shellFirst(() => ({ body: { data: widgetItem('audit', audit, { }) } })), { before: (window) => {
    window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} })
    Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get() { return this.classList?.contains('card-scroll') ? 343 : 0 } })
    Object.defineProperty(window.HTMLElement.prototype, 'offsetWidth', { configurable: true, get() { return this.tagName === 'TH' ? natural[this.textContent.trim()] ?? 0 : 0 } })
  } })
  assert.deepEqual(app.$$('[data-slot="audit"] thead th').map((th) => th.textContent.trim()), ['Event', 'Outcome'])
  const aside = app.$('[data-slot="audit"] tbody td [data-row-aside]')
  assert.ok(aside, 'a second line under the event')
  assert.match(aside.textContent, /^.+ · .*(ago|hr|min)/, `who, then when: ${aside.textContent}`)
  assert.ok(aside.querySelector('time')?.getAttribute('title'), 'the full time on hover')
})

// --- v6.1 polish: card grids in a side column, header widths, tip sides, amounts, date-times --------

test('polish: a side card stacks its values until it is wide enough for two columns', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { panelColumns } = app.dom.window.__backroomPresentation
  assert.equal(panelColumns({ columns: 2, aside: true }), '@[22rem]:grid-cols-2', 'two columns only once the side column has room')
  assert.equal(panelColumns({ columns: 1, aside: true }), '', 'one column stays one')
  assert.equal(panelColumns(null), panelColumns({ columns: 2, aside: false }), 'a main card keeps its breakpoints')
  assert.doesNotMatch(panelColumns({ columns: 2, aside: false }), /@\[/, 'which follow the page, not the card')
})

test('polish: a header is wide enough for its label and its sort arrow, in any language', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { labelRem } = app.dom.window.__backroomPresentation
  assert.ok(labelRem('Количество') > labelRem('Quantity'), 'the Russian label is the wider one')
  assert.ok(labelRem('Количество') * 16 >= 66 && labelRem('Количество') * 16 <= 82, `about Inter's width at 12 px: ${labelRem('Количество') * 16}`)
  assert.ok(labelRem('Id') < labelRem('Wm'), 'narrow letters count for less than wide ones')
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('quantity', { type: 'integer', title: 'Количество' }, { kind: 'integer', sortable: true, show_in_list: true })] })
  const list = await mount('/resources/articles', schema, (method, path) => path.split('?')[0] === '/resources/articles' ? listPage([{ id: 1, quantity: 3 }]) : incidental(method, path))
  const head = list.$$('main thead th').find((cell) => cell.textContent.includes('Количество'))
  assert.ok(head, 'the header')
  const icon = head.querySelector('button svg')
  assert.ok(icon, 'its sort arrow is drawn')
  assert.ok(!icon.getAttribute('class').split(' ').some((name) => /(^|:)hidden$/.test(name)), `and never hidden to save room: ${icon.getAttribute('class')}`)
})

test('polish: a chart tip turns once, at the column that keeps it off the tall bars', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { flipColumn } = app.dom.window.__backroomPresentation
  const flat = Array(10).fill(0.2)
  assert.equal(flipColumn(flat, 3), 5, 'an even chart turns in the middle')
  const rightHeavy = [0, 0, 0, 0, 0, 0.2, 0.9, 1, 0.9, 0.8]
  assert.ok(flipColumn(rightHeavy, 3) < 5, `tall bars on the right: it turns early, to stand left of them, turning at ${flipColumn(rightHeavy, 3)}`)
  const leftHeavy = [0.8, 0.9, 1, 0.9, 0.2, 0, 0, 0, 0, 0]
  assert.ok(flipColumn(leftHeavy, 3) > 5, `tall bars on the left: it stays right of its column longer, turning at ${flipColumn(leftHeavy, 3)}`)
  assert.equal(flipColumn([1], 3), 1, 'one column: no turn to plan')
})

test('polish: an amount loads with its currency\'s cents, and opening it is not an edit', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('price', { type: 'string', format: 'decimal', title: 'Price' }, { kind: 'decimal', display: { type: 'currency', code: 'EUR', minor_units: false } })] })
  const app = await mount('/resources/articles/records/1/edit', schema, (method) =>
    method === 'GET' ? { body: { data: { id: 1, price: '68.1' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : { body: { data: { id: 1, price: '70' }, version: 'v2', links: {} } })
  assert.equal(app.$('input[inputmode=decimal]').value, '68.10', 'two decimals as it loads')
  const unload = new app.dom.window.Event('beforeunload', { cancelable: true })
  app.dom.window.dispatchEvent(unload)
  assert.equal(unload.defaultPrevented, false, 'the shown cents are not a change')
  await app.type(app.$('input[inputmode=decimal]'), '70')
  assert.equal(app.$('input[inputmode=decimal]').value, '70', 'what is typed shows as typed')
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'PATCH', path: '/resources/articles/records/1', body: { price: '70' } }])
})

test('polish: a date and time reads and types with a space, and is sent with the T', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('launch_at', { type: 'string', format: 'date-time-local' }, { kind: 'date_time' }), field('opens_at', { type: 'string', format: 'time' }, { kind: 'time' })] })
  const app = await mount('/resources/articles/records/1/edit', schema, (method) =>
    method === 'GET' ? { body: { data: { id: 1, launch_at: '2026-12-10T09:00:00', opens_at: null }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : { body: { data: { id: 1 }, version: 'v2', links: {} } })
  const input = app.fieldInput('launch_at')
  assert.equal(input.value, '2026-12-10 09:00:00', 'a space, the way people write it')
  assert.equal(input.getAttribute('placeholder'), 'e.g. 2026-12-10 09:00', 'an example, not a format code')
  assert.equal(app.fieldInput('opens_at').getAttribute('placeholder'), 'e.g. 09:00')
  await app.type(input, '2026-12-11 14:30')
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'PATCH', path: '/resources/articles/records/1', body: { launch_at: '2026-12-11T14:30' } }])
})

test('polish: the palette keeps one height as results come and go, and marks each typed word', async () => {
  const app = await mount('/', m10Manifest(), (method, path) =>
    path.startsWith('/search') ? { body: { data: path.includes('zzzz') ? [] : [{ resource: 'articles', id: 7, title: 'Product notes for the launch', subtitle: null }] } } : incidental(method, path))
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  const box = app.$('[role=listbox]').parentElement
  assert.ok(box.className.split(' ').includes('h-80'), `a fixed height, not a cap: ${box.className}`)
  await app.type(app.$('input[role=combobox]'), 'launch product')
  await sleep(400)
  const option = app.$$('[role=option]').find((candidate) => candidate.textContent.includes('Product notes'))
  assert.ok(option, 'the record is offered')
  assert.deepEqual([...option.querySelectorAll('mark[data-match]')].map((mark) => mark.textContent), ['Product', 'launch'], 'each word, where it is')
  assert.ok(app.$('[role=listbox]').parentElement === box, 'the same box with results')
  await app.type(app.$('input[role=combobox]'), 'zzzz-nothing')
  await sleep(400)
  assert.ok(app.$('[role=listbox]').parentElement === box, 'and with none')
  assert.ok(box.querySelector('p.absolute'), 'the empty message sits inside the box, so nothing below moves')
})

test('polish: the latest panel links to the record\'s tab of all its children', async () => {
  const app = await mount('/resources/articles/records/1', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/comments')) return { body: { data: [{ id: 9, text: 'Newest comment', article_id: 1 }], page: 1, per_page: 1, total: null, has_more: true, has_more_exact: true, total_exact: false, labels: {} } }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  }, { settle: 90 })
  const link = app.$('[data-latest="latest.comments.article_id"] [data-latest-all]')
  assert.ok(link, 'a link in the panel\'s header')
  assert.match(link.textContent, /^View all comments ›$/i)
  await app.click(link)
  await sleep(50)
  const tab = app.$$('[role=tab]').find((candidate) => candidate.textContent === 'Comments')
  assert.equal(tab.getAttribute('aria-selected'), 'true', 'it opens the Comments tab')
})

test('polish: on a phone the agent-action and refused counts share a row', async () => {
  const schema = withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), tile('agent_actions', 'Agent actions (24 h)'), tile('refused', 'Refused (24 h)'), tile('active_tokens', 'Active tokens')])
  const app = await mount('/', schema, (method, path) => {
    if (path === '/governance') return { body: governance({ waiting: { count: 2, oldest: new Date().toISOString() }, agent_actions: 5, refused: 1, active_tokens: 3 }) }
    return incidental(method, path)
  }, { before: (window) => {
    window.ResizeObserver = class { observe() {} disconnect() {} }
    const computed = window.getComputedStyle.bind(window)
    window.getComputedStyle = (element) => {
      const style = computed(element)
      if (!element.classList?.contains('board-grid')) return style
      return new Proxy(style, { get: (target, key) => (key === 'getPropertyValue' ? (name) => (name === '--cols' ? '1' : target.getPropertyValue(name)) : target[key]) })
    }
  } })
  const spot = (name) => app.$(`[data-slot="governance:${name}"]`).style.gridColumn
  assert.equal(spot('agent_actions'), '1 / span 1')
  assert.equal(spot('refused'), '2 / span 1', 'beside it')
  assert.equal(spot('waiting'), '1 / span 2', 'every other card is the full width')
  assert.equal(spot('active_tokens'), '1 / span 2')
  assert.equal(app.$('.board-grid').style.gridTemplateColumns, 'repeat(2, minmax(0, 1fr))', 'as two halves')
})


// The loading grammar: content never goes away to signal loading. The control answers at once, the
// card's own hairline appears from 100 ms, a user's change dims from about 120 ms, a background
// refresh stays quiet, and every placeholder is sized by what is known.

test('loading grammar: an empty result stays, dimmed and inert, while the next search loads, and describes its own query', async () => {
  const app = await mount('/resources/articles?q=zz', m9Manifest(), withCount((method, path) => {
    if (!isRows(bare(path))) return incidental(method, path)
    const q = new URLSearchParams(path.split('?')[1] ?? '').get('q')
    return { ...listPage(q ? [] : rows3()), delay: q === 'zz' ? 0 : 400 }
  }, 0))
  const empty = app.$('main [data-empty-state]')
  assert.match(empty?.textContent ?? '', /No articles match/)
  await app.type(app.$('input[aria-label="Search"]'), 'zzz')
  assert.ok(await waitFor(() => app.dom.window.location.search.includes('q=zzz')), 'the search reached the URL')
  assert.ok(await waitFor(() => app.$('main [data-empty-state]')?.parentElement.getAttribute('data-stale') === 'change'), 'dimmed as a change the user made')
  assert.ok(app.$('main [data-empty-state]') === empty, 'the same empty state stays while the next search loads')
  assert.ok(empty.parentElement.hasAttribute('inert'), 'inert')
  assert.equal(app.$('[data-list-status]').textContent, '', 'an empty result has no range, and loading writes nothing in its place')
  assert.ok(await waitFor(() => !app.$('main [data-empty-state]')?.parentElement.hasAttribute('inert')), 'the next empty result lands in the same box')
  // Clearing the search: until the unfiltered rows land, the shown result is still the search's.
  await app.type(app.$('input[aria-label="Search"]'), '')
  assert.ok(await waitFor(() => !app.dom.window.location.search.includes('q=')))
  assert.ok(await waitFor(() => app.$('main [data-empty-state]')?.parentElement.hasAttribute('inert')))
  assert.match(app.$('main [data-empty-state]').textContent, /No articles match/, 'it still says what it is about')
  assert.doesNotMatch(app.$('main').textContent, /No articles yet/)
  assert.ok(await waitFor(() => app.$$('tbody[data-swap] tr').length === 3), 'the rows land')
  assert.ok(app.$('main [data-empty-state]') === null)
})

test('loading grammar: frozen rows keep their title link, its ↗ icon and their controls, inside an inert body; the footer keeps their range, dimmed', async () => {
  const schema = linkManifest()
  schema.resources[0].title_field = 'number'
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (isCount(path)) return countOf(60)
    if (shellRead(method, path) || !isRows(path)) return incidental(method, path)
    const second = path.includes('page=2')
    return { body: listBody(second ? [{ id: 9, number: 'B-9', site: 's', docs: 'd', note: 'n' }] : linkedRows, { page: second ? 2 : 1, total: 60, links: { 7: fieldLinks } }), delay: second ? 400 : 0 }
  })
  const title = () => app.$$('tbody[data-swap] a').find((link) => link.textContent === 'A-7')
  const icon = () => title()?.parentElement.querySelector('a[aria-label="Open link"]')
  assert.ok(icon(), 'the title has its link icon')
  app.$('button[aria-label="Next page"]').click()
  assert.ok(await waitFor(() => app.$('tbody[data-swap]')?.hasAttribute('inert')), 'the previous rows go inert')
  assert.match(title()?.getAttribute('href') ?? '', /\/admin\/resources\/articles\/records\/7$/, 'the title keeps its link')
  assert.match(title().className, /underline/, 'and its underline')
  assert.ok(icon(), 'and its ↗ icon')
  assert.ok(app.$$('tbody input[type=checkbox]').every((box) => !box.disabled), 'no box greys out')
  assert.ok(app.$$('tbody button[aria-label="Open row menu"]').every((button) => !button.disabled), 'nor any row menu')
  const range = app.$('[data-list-status]').textContent
  assert.match(range, /^1–\d+ of 60$/, 'the range of the rows on screen')
  assert.ok(await waitFor(() => app.$('[data-list-status]').classList.contains('stale-change')), 'dims with them')
  const next = app.$('button[aria-label="Next page"]')
  assert.equal(next.getAttribute('aria-busy'), 'true', 'the clicked control says it is busy')
  assert.ok(next.hasAttribute('data-busy'))
  assert.ok(await waitFor(() => /B-9/.test(app.$('tbody[data-swap]')?.textContent ?? '')))
  assert.ok(!app.$('tbody[data-swap]').hasAttribute('inert'))
  assert.notEqual(app.$('[data-list-status]').textContent, range, 'the next rows bring their own range')
  assert.ok(!app.$('[data-list-status]').classList.contains('stale-change'))
  assert.ok(app.$('button[aria-busy="true"]') === null, 'busy no more')
})

test('loading grammar: a change inside a list shows its own hairline from 100 ms, holds it 200 ms, dims as a change, and starts no page-wide bar', async () => {
  const delays = { 1: 0, 2: 450, 3: 130 }
  const app = await mount('/resources/articles', m9Manifest(), withCount((method, path) => {
    if (!isRows(bare(path))) return incidental(method, path)
    const page = Number(new URLSearchParams(path.split('?')[1] ?? '').get('page')) || 1
    return { ...listPage(rows3().map((row) => ({ ...row, id: row.id + page * 10, title: `P${page} ${row.title}` })), page, 60), delay: delays[page] }
  }, 60))
  const bar = () => app.$('.list-progress')
  const shown = () => bar()?.getAttribute('data-list-progress') === 'shown'
  assert.ok(bar(), 'the hairline is in the card')
  assert.ok(!shown())
  app.$('button[aria-label="Next page"]').click()
  await sleep(60)
  assert.ok(!shown(), 'not before 100 ms')
  await sleep(90)
  assert.ok(shown(), 'shown by 150 ms')
  assert.equal(app.$('tbody[data-swap]').getAttribute('data-stale'), 'change', 'the previous rows dim as a change')
  await sleep(200)
  assert.ok(app.$('[data-progress]') === null, 'no page-wide bar for a change inside the card')
  assert.ok(await waitFor(() => !app.$('tbody[data-swap]').hasAttribute('inert')), 'page 2 landed')
  await sleep(30)
  assert.ok(!shown(), 'gone once it landed')
  // A 130 ms reply: shown at 100 ms, held 200 ms from then.
  app.$('button[aria-label="Next page"]').click()
  await sleep(220)
  assert.match(app.$('tbody[data-swap]').textContent, /P3 First/, 'page 3 landed')
  assert.ok(shown(), 'held past the reply, so it never blinks')
  await sleep(200)
  assert.ok(!shown(), 'then gone')
  // Back to page 2, cached: its refetch is a background refresh, quiet and without a hairline.
  delays[2] = 400
  app.$('button[aria-label="Previous page"]').click()
  assert.ok(await waitFor(() => app.$('tbody[data-swap]')?.getAttribute('data-stale') === 'refresh'), 'a refresh dims the quiet way')
  assert.ok(!shown(), 'and shows no hairline')
})

test('loading grammar: the count badge and "of N" keep the previous count, dimmed, while a new query is counted', async () => {
  const app = await mount('/resources/articles', m9Manifest(), (method, path) => {
    if (isCount(path)) return path.includes('q=') ? { ...countOf(1), delay: 500 } : countOf(30)
    if (shellRead(method, path) || !isRows(bare(path))) return incidental(method, path)
    return path.includes('q=') ? listPage([article({ id: 1, title: 'First' })], 1, 1) : listPage(rows3(), 1, 30)
  })
  assert.equal(app.$('[data-count-badge]').textContent, '30')
  await app.type(app.$('input[aria-label="Search"]'), 'f')
  assert.ok(await waitFor(() => app.$$('tbody[data-swap] tr').length === 1), 'the searched rows land first')
  await sleep(200)
  const badge = app.$('[data-count-badge]')
  assert.equal(badge.textContent, '30', 'the badge never blanks')
  assert.match(badge.className, /stale-change/, 'it dims as a change')
  assert.match(app.$('[data-list-status]').textContent, /of 30/, 'nor does the footer\'s "of N"')
  assert.match(app.$('[data-list-status]').className, /stale-change/)
  assert.ok(await waitFor(() => app.$('[data-count-badge]').textContent === '1'), 'the new count lands')
  assert.doesNotMatch(app.$('[data-count-badge]').className, /stale/)
})

test('loading grammar: Approvals keeps its empty state while another view loads, with no footer strip; Audit never collapses', async () => {
  const approvals = await mount('/approvals', m10Manifest(), (method, path) => {
    if (path.startsWith('/approvals?') && path.includes('view=history')) return { body: named([]), delay: 400 }
    return incidental(method, path)
  })
  const empty = approvals.$('main [data-empty-state]')
  assert.match(empty?.textContent ?? '', /All caught up/)
  approvals.$$('[role=tab]').find((tab) => tab.textContent === 'History').click()
  assert.ok(await waitFor(() => approvals.$('main [data-empty-state]')?.parentElement.hasAttribute('inert')))
  assert.ok(approvals.$('main [data-empty-state]') === empty, 'the empty state stays')
  assert.match(empty.textContent, /All caught up/, 'and describes the view it answered')
  assert.ok(approvals.$('main [data-approvals-footer]') === null, 'no footer strip')
  assert.ok(await waitFor(() => /Nothing here yet/.test(approvals.$('main').textContent)))

  const audit = await mount('/audit?outcome=denied', m10Manifest(), (method, path) => {
    if (path.startsWith('/audit?outcome=error')) return { body: auditPage([]), delay: 400 }
    return incidental(method, path)
  })
  const none = audit.$('main [data-empty-state]')
  assert.match(none?.textContent ?? '', /No matching events/)
  popTo(audit, '/audit?outcome=error')
  assert.ok(await waitFor(() => audit.$('main [data-empty-state]')?.parentElement.hasAttribute('inert')), 'the card keeps its empty state while the filter loads')
  assert.ok(audit.$('main [data-empty-state]') === none)
  assert.ok(await waitFor(() => !audit.$('main [data-empty-state]')?.parentElement.hasAttribute('inert')))
})

test('loading grammar: the audit page\'s 50 rows never size a record\'s Activity tab, and an empty result never zeroes its family', async () => {
  const app = await mount('/audit', m10Manifest(), (method, path) => {
    if (shellRead(method, path) && !path.startsWith('/audit')) return incidental(method, path)
    if (path.startsWith('/audit?resource=')) return { body: auditPage(auditRows('r', 2)), delay: 600 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('a', 50)) }
    if (path.startsWith('/resources/articles/records/1')) return recordReply()
    return incidental(method, path)
  })
  assert.equal(app.$$('main section li').length, 50)
  popTo(app, '/resources/articles/records/1?tab=activity')
  assert.ok(await waitFor(() => app.$$('main [data-activity-placeholder]').length > 0), 'the Activity placeholder')
  assert.equal(app.$$('main [data-activity-placeholder]').length, 3, 'an unseen tab starts compact, whatever the audit page held')
  const cache = cacheApi(app)
  cache.rememberRowCount(['list', 'articles', '?a'], 7, ['list', 'articles'])
  cache.rememberRowCount(['list', 'articles', '?b'], 0, ['list', 'articles'])
  assert.equal(cache.rowCount(['list', 'articles', '?c'], 25, ['list', 'articles']), 7, 'an empty result leaves the family\'s count')
  assert.equal(cache.rowCount(['list', 'articles', '?b'], 25, ['list', 'articles']), 0, 'its own key remembers 0')
  assert.equal(cache.knownRowCount(['list', 'articles', '?b']), 0)
})

test('loading grammar: a tab known to be empty draws the empty state\'s box, not rows', async () => {
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) => {
    if (shellRead(method, path) && !path.startsWith('/audit')) return incidental(method, path)
    if (path.startsWith('/audit')) return { body: auditPage([]), delay: 400 }
    if (path.startsWith('/resources/comments')) return { body: listBody([], { per_page: 10 }), delay: 400 }
    return recordReply()
  })
  const cache = cacheApi(app)
  cache.rememberRowCount(['audit', '', '?resource=articles&record=1&page=1&per_page=20'], 0)
  cache.rememberRowCount(['relation', 'articles', '1', 'related.comments.article_id', '?filter%5Barticle_id%5D%5Beq%5D=1&per_page=10&fields=text%2Cid%2Carticle_id'], 0)
  app.$$('[role=tab]').find((tab) => tab.textContent === 'Activity').click()
  assert.ok(await waitFor(() => app.$('main [data-empty-placeholder]')), 'the empty state\'s box')
  assert.equal(app.$$('main [data-activity-placeholder]').length, 0, 'no rows')
  assert.ok(await waitFor(() => /No activity yet/.test(app.$('main').textContent)))
  assert.ok(app.$('main [data-empty-placeholder]') === null)
  app.$$('[role=tab]').find((tab) => tab.textContent === 'Comments').click()
  assert.ok(await waitFor(() => app.$('main [data-empty-placeholder]')), 'a related tab too')
  assert.equal(app.$$('main [data-empty-placeholder] .skeleton').length, 3, 'with its New button\'s box')
  assert.equal(app.$$('main tbody tr').length, 0, 'and no rows')
  assert.ok(await waitFor(() => /No comments yet/.test(app.$('main').textContent)))
})

test('loading grammar: a tab switch keeps the previous panel\'s height until the new tab settles, a second at most', async () => {
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) => {
    if (shellRead(method, path) && !path.startsWith('/audit')) return incidental(method, path)
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('a', 2)), delay: 300 }
    if (path.startsWith('/resources/comments')) return { body: listBody([]), delay: 3000 }
    return recordReply()
  }, { before: (window) => Object.defineProperty(window.HTMLElement.prototype, 'offsetHeight', { configurable: true, get() { return this.hasAttribute('data-tab-panel') ? 640 : 0 } }) })
  const panel = () => app.$('[data-tab-panel]')
  const tab = (label) => app.$$('[role=tab]').find((candidate) => candidate.textContent === label)
  assert.equal(panel().style.minHeight, '')
  tab('Activity').click()
  await sleep(40)
  assert.equal(panel().style.minHeight, '640px', 'Details\' height holds while Activity loads')
  assert.ok(await waitFor(() => app.$$('main section li').length === 2), 'its rows land')
  assert.equal(panel().style.minHeight, '', 'and release it')
  tab('Details').click()
  await sleep(40)
  assert.equal(panel().style.minHeight, '', 'a tab with nothing to load settles at once')
  tab('Comments').click()
  await sleep(40)
  assert.equal(panel().style.minHeight, '640px')
  await sleep(1100)
  assert.equal(panel().style.minHeight, '', 'a tab still loading after a second lets go')
})

test('loading grammar: the Activity footer keeps the shown page\'s buttons, inert, while the next page loads', async () => {
  const app = await mount('/resources/articles/records/1?tab=activity', m9Manifest(), (method, path) => {
    if (shellRead(method, path) && !path.startsWith('/audit')) return incidental(method, path)
    if (path.startsWith('/audit') && path.includes('&page=2&')) return { body: { ...auditPage(auditRows('b', 2), { page: 2, total: 22 }), per_page: 20 }, delay: 400 }
    if (path.startsWith('/audit')) return { body: { ...auditPage(auditRows('a', 20), { total: 22 }), per_page: 20 } }
    return recordReply()
  })
  const footer = () => app.$('main [data-activity-footer]')
  const button = (label) => [...footer().querySelectorAll('button')].find((candidate) => candidate.textContent === label)
  assert.equal(button('Newer').disabled, true)
  assert.equal(button('Older').disabled, false)
  button('Older').click()
  await sleep(60)
  assert.ok(footer().hasAttribute('inert'), 'inert while page 2 loads')
  assert.equal(button('Newer').disabled, true, 'its buttons stay as they were')
  assert.equal(button('Older').disabled, false, 'none greys out')
  assert.ok(await waitFor(() => !footer()?.hasAttribute('inert')), 'page 2 landed')
  assert.equal(button('Newer').disabled, false)
  assert.equal(button('Older').disabled, true, 'nothing older than page 2')
})

// ---------------------------------------------------------------------------------------------
// The filter toolbar: pinned slots, segmented chips, value panels, the searchable menu, history.

/** A list with one filter of each kind, three pinned (an unknown pin dropped). */
const filterUx = ({ quick = ['status', 'nope', 'low_stock', 'band'], extra = [] } = {}) => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true, filterable: true, searchable: true }),
      field('status', { type: ['string', 'null'], enum: ['draft', 'review', 'published', null] }, { show_in_list: true, filterable: true, kind: 'enum' }),
      field('quantity', { type: 'integer' }, { filterable: true, filter_operators: ['eq', 'gt', 'gte', 'lt', 'lte', 'in', 'null'] }),
      field('price', { type: 'number' }, { filterable: true, kind: 'decimal' }),
      field('placed_at', { type: 'string', format: 'date-time' }, { filterable: true, kind: 'timestamp', filter_operators: ['gt', 'gte', 'lt', 'lte', 'within', 'null'] }),
      field('opens_at', { type: 'string', format: 'time' }, { filterable: true, kind: 'time', filter_operators: ['eq', 'gt', 'gte', 'lt', 'lte', 'null'] }),
      field('ships_on', { type: 'string', format: 'date' }, { filterable: true, kind: 'date', writable: false, via: { resource: 'suppliers', field: 'supplier_id', hops: 1 }, filter_operators: ['eq', 'in'] }),
      field('author_id', { type: ['integer', 'null'] }, { filterable: true, kind: 'relation', relation: { target_resource: 'articles', display_field: 'title' }, relation_kind: 'belongs_to' }),
      ...extra,
    ],
  })
  Object.assign(schema.resources[0], {
    quick_filters: quick,
    filters: [
      { name: 'low_stock', label: 'Low stock', help: null, input_schema: { type: 'boolean', const: true, title: 'Low stock' } },
      { name: 'band', label: 'Price band', help: null, input_schema: { type: 'string', title: 'Price band', oneOf: [{ const: 'low', title: 'Under €20' }, { const: 'mid', title: '€20–50' }, { const: 'high', title: 'Over €50' }] } },
    ],
  })
  return schema
}
const emptyPage = () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
/** The router's own index of the current history entry. */
const historyAt = (app) => app.dom.window.history.state?.backroomIndex
const shownSearch = (app) => decodeURIComponent(app.dom.window.location.search)
const menuSearch = (app) => app.$('input[aria-label="Search filters"]')
const menuRow = (app, text) => app.$$('[role=menu] button').find((row) => rowText(row) === text)

test('filter shorthand: numbers with operators, ranges, a Unicode minus and a decimal comma; errors never apply', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  const { parseNumber, parseText } = app.dom.window.__backroomFilters
  const read = (text, options) => {
    const parsed = parseNumber(text, options)
    return parsed.error ?? parsed.conditions.map((condition) => `${condition.op} ${condition.value}`).join(' & ')
  }
  const quantity = { integer: true, allowed: ['eq', 'gt', 'gte', 'lt', 'lte', 'in', 'null'], label: 'Quantity' }
  const table = [
    ['5', {}, 'eq 5'],
    ['>1', {}, 'gt 1'],
    [' >= 1 ', {}, 'gte 1'],
    ['≥1', {}, 'gte 1'],
    ['<=5', {}, 'lte 5'],
    ['≤5', {}, 'lte 5'],
    ['<5', {}, 'lt 5'],
    ['!=5', {}, 'ne 5'],
    ['≠5', {}, 'ne 5'],
    ['=5', {}, 'eq 5'],
    ['-3', {}, 'eq -3'],
    ['−3', {}, 'eq -3'],
    ['>-2.5', {}, 'gt -2.5'],
    ['1,5', {}, 'eq 1.5'],
    ['1..5', {}, 'gte 1 & lte 5'],
    ['-5..-1', {}, 'gte -5 & lte -1'],
    ['1,5..2,25', {}, 'gte 1.5 & lte 2.25'],
    ['', {}, ''],
    ['5..1', {}, 'Put the smaller number first'],
    ['1.5', quantity, 'Whole numbers only'],
    ['>1,5', quantity, 'Whole numbers only'],
    ['2', quantity, 'eq 2'],
    ['!=2', quantity, '≠ isn\'t available for Quantity'],
    ['≠2', quantity, '≠ isn\'t available for Quantity'],
    ['1..4', { allowed: ['eq', 'gt'], label: 'Quantity' }, 'between isn\'t available for Quantity'],
    ['abc', {}, 'A number, >1, <=5 or 1..5'],
    ['>>1', {}, 'A number, >1, <=5 or 1..5'],
    ['1..', {}, 'A number, >1, <=5 or 1..5'],
  ]
  for (const [text, options, expected] of table) assert.equal(read(text, options), expected, `parseNumber(${JSON.stringify(text)})`)
  const text = (typed, mode, allowed) => parseText(typed, mode, allowed).map((condition) => `${condition.op} ${condition.value}`).join('')
  assert.equal(text('"Hello"', 'contains', ['eq', 'contains']), 'eq Hello', 'quoted is exact')
  assert.equal(text('Hello', 'contains', ['eq', 'contains']), 'contains Hello')
  assert.equal(text('Hello', 'contains', ['eq', 'in']), 'eq Hello', 'a via field compares exactly')
  assert.equal(text('  ', 'contains', ['eq', 'contains']), '')
})

test('filter number panel: one shorthand input with a live reading; an error shows inline and applies nothing; Enter applies', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  await addFilter(app, 'quantity')
  const input = filterPanel(app).querySelector('input[aria-label="quantity"]')
  await app.type(input, '1')
  await app.type(input, '10')
  assert.equal(filterPanel(app).querySelector('[data-number-preview]').textContent, 'quantity = 10', 'a live reading')
  assert.deepEqual(lists(app), ['/resources/articles'], 'typing `10` never filters by `1` first')
  await app.type(input, '1.5')
  await press(app, 'Enter', input)
  assert.equal(filterPanel(app).querySelector('[data-number-preview]').textContent, 'Whole numbers only')
  assert.equal(input.getAttribute('aria-invalid'), 'true')
  await app.type(input, '!=2')
  await press(app, 'Enter', input)
  assert.equal(filterPanel(app).querySelector('[data-number-preview]').textContent, '≠ isn\'t available for quantity')
  assert.deepEqual(lists(app), ['/resources/articles'], 'no error applies')
  await app.type(input, '2..9')
  await press(app, 'Enter', input)
  assert.equal(shownSearch(app), '?filter[quantity][gte]=2&filter[quantity][lte]=9')
  assert.ok(menuSearch(app), 'Enter finished the panel: the menu is back at its root')
  // A blur applies too, and a new value replaces every condition on the field.
  await app.click(app.$('[data-chip=quantity] [data-values]'))
  const again = filterPanel(app).querySelector('input[aria-label="quantity"]')
  assert.equal(again.value, '2..9')
  await app.type(again, '>3')
  again.dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  again.dispatchEvent(new app.dom.window.FocusEvent('blur'))
  await sleep(50)
  assert.equal(shownSearch(app), '?filter[quantity][gt]=3')
})

test('filter operators: each field offers only what the server takes; time and via dates have no presets; a timestamp has presets and no exact `eq`', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  await addFilter(app, 'ships_on')
  assert.ok(panelButton(app, 'Today') === undefined, 'a via date: no presets')
  assert.ok(filterPanel(app).querySelector('[data-mode-switch]') === null, 'and one operator only (`eq`)')
  assert.ok(panelButton(app, 'Is empty') === undefined)
  await press(app, 'Escape')
  await addFilter(app, 'opens_at')
  assert.ok(panelButton(app, 'Today') === undefined, 'a time of day: no presets')
  assert.deepEqual([...filterPanel(app).querySelectorAll('[data-mode-switch] button')].map((button) => button.textContent), ['on', 'before', 'after', 'between'])
  await press(app, 'Escape')
  await addFilter(app, 'placed_at')
  assert.deepEqual([...filterPanel(app).querySelectorAll('[data-mode-switch] button')].map((button) => button.textContent), ['is', 'on', 'before', 'after', 'between', 'Exact time…'])
  assert.deepEqual([...filterPanel(app).querySelectorAll('button[aria-pressed]')].map((button) => button.textContent).slice(6, 14), ['Today', 'Yesterday', 'Last 7 days', 'Last 30 days', 'Last 90 days', 'Month to date', 'Last month', 'Year to date'])
  await app.click(panelButton(app, 'Exact time…'))
  assert.deepEqual([...filterPanel(app).querySelectorAll('select[aria-label="Condition"] option')].map((option) => option.value), ['gt', 'gte', 'lt', 'lte'], 'no exact `eq` on an instant')
  await app.click(panelButton(app, 'is'))
  await app.click(panelButton(app, 'Last 7 days'))
  assert.equal(shownSearch(app), '?filter[placed_at][within]=7d')
  assert.equal(app.$('[data-chip=placed_at] [data-values]').textContent, 'Last 7 days')
  // Any `{n}d` from a link reads as its days.
  const linked = await mount('/resources/articles?filter[placed_at][within]=14d', filterUx(), emptyPage)
  assert.equal(linked.$('[data-chip=placed_at] [data-values]').textContent, 'Last 14 days')
  // An enum whose operators leave out `ne` offers no "is not".
  const narrow = filterUx()
  narrow.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'status')['x-admin'].filter_operators = ['in']
  const enumApp = await mount('/resources/articles?filter[status][eq]=draft', narrow, emptyPage)
  await enumApp.click(enumApp.$('[data-pin=status] [data-values]'))
  assert.ok(filterPanel(enumApp).querySelector('[data-mode-switch]') === null, 'no "is not" without `ne`')
  assert.ok(panelButton(enumApp, 'Is empty') === undefined, 'no "Is empty" without `null`')
  assert.equal([...filterPanel(enumApp).querySelectorAll('input[type=checkbox]')].filter((box) => box.checked).length, 1, 'an `eq` link loads as one checked value')
  // Day presets mean nothing on a time of day, even where a manifest offers `within` for one.
  const timely = filterUx()
  timely.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'opens_at')['x-admin'].filter_operators = ['gt', 'gte', 'lt', 'lte', 'within']
  const timeApp = await mount('/resources/articles', timely, emptyPage)
  await addFilter(timeApp, 'opens_at')
  assert.ok(panelButton(timeApp, 'Today') === undefined, 'still no presets on a time of day')
})

test('filter chips: two values then +n, the operator switch applies at once, and Backspace removes a chip and moves focus on', async () => {
  const app = await mount('/resources/articles?filter[title][contains]=a&filter[status][in]=draft,review,published&filter[quantity][gt]=1', filterUx({ quick: [] }), emptyPage)
  const values = app.$('[data-chip=status] [data-values]')
  assert.equal(values.textContent, 'Draft, Review +1')
  assert.equal(values.getAttribute('title'), 'Draft, Review, Published')
  assert.equal(values.getAttribute('aria-label'), 'Draft, Review, Published')
  assert.equal(app.$('[data-chip=status] button[aria-label$="Condition of status"]').textContent, 'is any of')
  // A number chip's operator switch keeps the value.
  const before = historyAt(app)
  await app.click(app.$('[data-chip=quantity] button[aria-label$="Condition of quantity"]'))
  assert.deepEqual(app.$$('[role=menu] [role=menuitem]').map((item) => item.textContent), ['is', 'greater than', 'at least', 'less than', 'at most', 'between'])
  await app.click(app.$$('[role=menu] [role=menuitem]').find((item) => item.textContent === 'at least'))
  assert.equal(shownSearch(app), '?filter[title][contains]=a&filter[status][in]=draft,review,published&filter[quantity][gte]=1', 'in place, in URL order')
  assert.equal(historyAt(app), before + 1, 'one history entry')
  // Backspace on a chip's stop removes it; focus goes to the next chip.
  const statusValues = app.$('[data-chip=status] [data-values]')
  statusValues.focus()
  await press(app, 'Backspace', statusValues)
  await sleep(50)
  assert.equal(shownSearch(app), '?filter[title][contains]=a&filter[quantity][gte]=1')
  assert.ok(app.dom.window.document.activeElement === app.$('[data-chip=quantity] button[aria-label$="Condition of quantity"]'), 'the next chip has focus')
  const last = app.$('[data-chip=quantity] [data-values]')
  last.focus()
  await press(app, 'Delete', last)
  await sleep(50)
  assert.equal(shownSearch(app), '?filter[title][contains]=a')
  assert.ok(app.dom.window.document.activeElement === app.$('[data-chip=title] button[aria-label="Remove filter title"]'), 'without a next chip, the one before')
  // ← and → move between stops; the toolbar is one tab stop.
  const toolbar = app.$('[role=toolbar][aria-label="Filters"]')
  assert.equal([...toolbar.querySelectorAll('[data-stop]')].filter((stop) => stop.tabIndex === 0).length, 1)
  // "+ Filter" comes before the added chips, so the stop after the last chip is Clear.
  await press(app, 'ArrowRight', app.dom.window.document.activeElement)
  assert.ok(app.dom.window.document.activeElement === app.$('[data-stop=clear]'))
  assert.equal(app.$('[data-stop=clear]').tabIndex, 0)
})

test('filter chips: an enum offers "is not" only for one value, and the switch to it applies', async () => {
  const app = await mount('/resources/articles?filter[status][in]=draft', filterUx({ quick: [] }), emptyPage)
  await app.click(app.$('[data-chip=status] button[aria-label$="Condition of status"]'))
  assert.deepEqual(app.$$('[role=menu] [role=menuitem]').map((item) => item.textContent), ['is', 'is not', 'is empty', 'is not empty'])
  await app.click(app.$$('[role=menu] [role=menuitem]').find((item) => item.textContent === 'is not'))
  assert.equal(shownSearch(app), '?filter[status][ne]=draft')
  const two = await mount('/resources/articles?filter[status][in]=draft,review', filterUx({ quick: [] }), emptyPage)
  await two.click(two.$('[data-chip=status] button[aria-label$="Condition of status"]'))
  assert.deepEqual(two.$$('[role=menu] [role=menuitem]').map((item) => item.textContent), ['is any of', 'is empty', 'is not empty'])
})

test('pinned slots: unknown names dropped, a pill becomes its chip in place (same node, same slot), toggles press in place, nothing shows twice', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  const slots = () => app.$$('[data-pin]')
  assert.deepEqual(slots().map((slot) => slot.dataset.pin), ['status', 'low_stock', 'band'], 'the unknown `nope` is dropped')
  const slot = slots()[0]
  const trigger = slot.querySelector('[data-trigger]')
  assert.match(trigger.className, /border-dashed/, 'an inactive pill is dashed')
  assert.equal(trigger.textContent, 'status')
  await app.click(trigger)
  const box = [...filterPanel(app).querySelectorAll('label')].find((label) => label.textContent.includes('Draft')).querySelector('input')
  await app.click(box)
  assert.equal(shownSearch(app), '?filter[status][in]=draft')
  assert.ok(slots()[0] === slot, 'the same slot element, in the same place')
  assert.ok(slot.querySelector('[data-trigger]') === trigger, 'its trigger is the same node: the open panel keeps its anchor')
  assert.ok(filterPanel(app), 'and the panel is still open')
  assert.equal(slot.getAttribute('aria-label'), 'status is Draft')
  assert.ok(app.$('[data-chip=status]') === null, 'never also an unpinned chip')
  await press(app, 'Escape')
  // A toggle pill presses in place and has no ×.
  const toggle = slots()[1].querySelector('button')
  assert.equal(toggle.getAttribute('aria-pressed'), 'false')
  await app.click(toggle)
  assert.equal(shownSearch(app), '?filter[status][in]=draft&filter[low_stock]=true')
  assert.ok(slots()[1].querySelector('button') === toggle)
  assert.equal(toggle.getAttribute('aria-pressed'), 'true')
  assert.equal(slots()[1].querySelectorAll('button').length, 1, 'no ×')
  // A named select pick applies and closes.
  await app.click(slots()[2].querySelector('[data-trigger]'))
  await app.click(panelButton(app, 'Under €20'))
  assert.equal(shownSearch(app), '?filter[status][in]=draft&filter[low_stock]=true&filter[band]=low')
  assert.ok(filterPanel(app) === null)
  assert.equal(slots()[2].querySelector('[data-trigger]').textContent, 'Price band: Under €20')
  // Clear shows only while something is filtered.
  await app.click(app.button('Clear'))
  assert.equal(shownSearch(app), '')
  assert.ok(app.button('Clear') === undefined)
})

test('filter history: one entry per panel session, a return to the start steps back, two filters from the menu are two Back steps', async () => {
  const app = await mount('/resources/articles', filterUx({ quick: [] }), emptyPage)
  const start = historyAt(app)
  const check = async (label) => app.click([...filterPanel(app).querySelectorAll('label')].find((candidate) => candidate.textContent.includes(label)).querySelector('input'))
  // A: push, replace, then one Back undoes the whole session.
  await addFilter(app, 'status')
  await check('Draft')
  assert.equal(historyAt(app), start + 1, 'the first change pushes')
  await check('Review')
  assert.equal(historyAt(app), start + 1, 'the next replaces')
  assert.equal(shownSearch(app), '?filter[status][in]=draft,review')
  await press(app, 'Escape')
  assert.equal(historyAt(app), start + 1, 'closing writes nothing')
  app.dom.window.history.back()
  await sleep(100)
  assert.equal(shownSearch(app), '')
  assert.equal(historyAt(app), start)
  // B: push, then unchecking back to the start steps back instead of pushing a copy of it.
  await addFilter(app, 'status')
  await check('Draft')
  assert.equal(historyAt(app), start + 1)
  await check('Draft')
  await sleep(100)
  assert.equal(shownSearch(app), '')
  assert.equal(historyAt(app), start, 'no second entry for the start')
  // A click right after that step back reads the state it left, not the URL before it.
  await check('Review')
  await check('Draft')
  await sleep(100)
  assert.equal(shownSearch(app), '?filter[status][in]=draft,review')
  assert.equal(historyAt(app), start + 1)
  await press(app, 'Escape')
  app.dom.window.history.back()
  await sleep(100)
  // Two filters from the menu's root: two sessions, two Back steps.
  await app.click(app.$('button[aria-label="Add filter"]'))
  await app.type(menuSearch(app), 'draf')
  await press(app, 'Enter', menuSearch(app))
  assert.equal(menuSearch(app).value, '', 'the search clears for the next filter')
  assert.ok(app.dom.window.document.activeElement === menuSearch(app), 'and keeps focus')
  await app.type(menuSearch(app), 'last 7')
  assert.equal(app.$('[role=menu] button[data-active]').textContent, 'placed_at: Last 7 days')
  await press(app, 'Enter', menuSearch(app))
  assert.equal(shownSearch(app), '?filter[status][in]=draft&filter[placed_at][within]=7d')
  assert.equal(historyAt(app), start + 2)
  await press(app, 'Escape', menuSearch(app))
  app.dom.window.history.back()
  await sleep(100)
  assert.equal(shownSearch(app), '?filter[status][in]=draft')
  app.dom.window.history.back()
  await sleep(100)
  assert.equal(shownSearch(app), '')
})

test('filter history: × is one entry, Shift+F clears with an Undo toast that steps back', async () => {
  const app = await mount('/resources/articles?filter[status][in]=draft&filter[quantity][gt]=1', filterUx({ quick: [] }), emptyPage)
  const start = historyAt(app)
  await app.click(app.$('button[aria-label="Remove filter status"]'))
  assert.equal(shownSearch(app), '?filter[quantity][gt]=1')
  assert.equal(historyAt(app), start + 1)
  app.dom.window.history.back()
  await sleep(100)
  assert.equal(shownSearch(app), '?filter[status][in]=draft&filter[quantity][gt]=1')
  const body = app.dom.window.document.body
  const cleared = await press(app, 'F', body, { shiftKey: true, code: 'KeyF' })
  assert.equal(cleared.defaultPrevented, true)
  assert.equal(shownSearch(app), '')
  assert.equal(historyAt(app), start + 1)
  const toast = app.$$('[role=status]').find((node) => node.textContent.includes('Filters cleared'))
  assert.ok(toast, 'a "Filters cleared" toast')
  await app.click([...toast.querySelectorAll('button')].find((button) => button.textContent === 'Undo'))
  await sleep(100)
  assert.equal(shownSearch(app), '?filter[status][in]=draft&filter[quantity][gt]=1', 'Undo steps back')
  // The toast goes with any change of location.
  await press(app, 'F', body, { shiftKey: true, code: 'KeyF' })
  assert.ok(app.$$('[role=status]').some((node) => node.textContent.includes('Filters cleared')))
  await app.click(app.$('button[aria-label="Add filter"]'))
  await addFilter(app, 'status')
  await app.click([...filterPanel(app).querySelectorAll('label')].find((label) => label.textContent.includes('Draft')).querySelector('input'))
  assert.ok(!app.$$('[role=status]').some((node) => node.textContent.includes('Filters cleared')), 'gone once the URL moved on')
})

test('filter shortcuts: F opens the menu (any layout\'s F key), but never while typing, with a modifier, composing or with the menu open; Shift+F needs a filter', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  const body = app.dom.window.document.body
  const searchBox = app.$('input[aria-label="Search"]')
  for (const [target, extra, why] of [
    [searchBox, {}, 'typing in the search'],
    [body, { ctrlKey: true }, 'with Ctrl'],
    [body, { metaKey: true }, 'with ⌘'],
    [body, { altKey: true }, 'with Alt'],
    [body, { isComposing: true }, 'while composing'],
    [body, { repeat: true }, 'a held key'],
  ]) {
    const event = await press(app, 'f', target, { code: 'KeyF', ...extra })
    assert.ok(app.$('[role=menu]') === null, why)
    assert.equal(event.defaultPrevented, false, why)
  }
  const shifted = await press(app, 'F', body, { shiftKey: true, code: 'KeyF' })
  assert.equal(shifted.defaultPrevented, false, 'Shift+F with nothing to clear does nothing')
  assert.equal(app.$$('[role=status]').some((node) => node.textContent.includes('Filters cleared')), false)
  const russian = await press(app, 'а', body, { code: 'KeyF' })
  assert.equal(russian.defaultPrevented, true)
  assert.ok(app.$('[role=menu]'), 'a Russian layout\'s F key opens the menu')
  assert.ok(app.dom.window.document.activeElement === menuSearch(app), 'with focus in its search')
  // With the menu open, F is typed into its search, not handled again.
  const again = await press(app, 'f', menuSearch(app), { code: 'KeyF' })
  assert.equal(again.defaultPrevented, false)
  await press(app, 'Escape', menuSearch(app))
  assert.ok(app.$('[role=menu]') === null)
  assert.ok(app.dom.window.document.activeElement === app.$('button[aria-label="Add filter"]'), 'Escape gives focus back to "+ Filter"')
  // Another layout's letter in another place (Dvorak's `u` on the F key) isn't F.
  await press(app, 'u', body, { code: 'KeyF' })
  assert.ok(app.$('[role=menu]') === null)
})

test('filter menu: matching at its root asks the server nothing; a relation search enters its panel and asks once after 200 ms', async () => {
  const app = await mount('/resources/articles', filterUx({ quick: [] }), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 7, label: 'Ada' }] } }
    return emptyPage()
  })
  await app.click(app.$('button[aria-label="Add filter"]'))
  const before = app.calls.length
  for (const typed of ['a', 'ad', 'ada', 'ádá', 'pub', 'last', 'under']) await app.type(menuSearch(app), typed)
  await sleep(300)
  assert.equal(app.calls.length, before, 'no request while typing at the root')
  await app.type(menuSearch(app), 'Pub')
  assert.deepEqual(app.$$('[role=menu] button').map((row) => row.textContent), ['status: Published', 'Search author_id for “Pub”…'], 'values match without case, and relations offer a search')
  await app.type(menuSearch(app), 'ünder')
  assert.deepEqual(app.$$('[role=menu] button').map((row) => row.textContent), ['Price band: Under €20', 'Search author_id for “ünder”…'], 'without accents, by word prefix')
  await app.type(menuSearch(app), 'ad')
  menuRow(app, 'Search author_id for “ad”…').click()
  await sleep(50)
  const options = () => app.calls.filter((call) => call.path.startsWith('/resources/articles/options'))
  assert.equal(filterPanel(app).querySelector('input[type=search]').value, 'ad', 'the search carries into the panel')
  assert.equal(options().length, 0, 'not before 200 ms')
  await sleep(300)
  assert.deepEqual(options().map((call) => call.path), ['/resources/articles/options?field=author_id&purpose=display&q=ad&limit=50'])
  await app.click(filterPanel(app).querySelector('input[type=checkbox]'))
  assert.equal(shownSearch(app), '?filter[author_id][in]=7')
  assert.equal(app.$('[data-chip=author_id] [data-values]').textContent, 'Ada', 'the picked title, before the list\'s labels arrive')
  // Backspace on the panel's empty search goes back to the root; at the root, to the last chip.
  const box = filterPanel(app).querySelector('input[type=search]')
  await app.type(box, '')
  await press(app, 'Backspace', box)
  assert.ok(menuSearch(app), 'back at the root')
  await press(app, 'Backspace', menuSearch(app))
  assert.ok(app.$('[role=menu]') === null)
  assert.ok(app.dom.window.document.activeElement === app.$('[data-chip=author_id] [data-values]'), 'the last chip has focus')
  assert.equal(shownSearch(app), '?filter[author_id][in]=7', 'and it is still there')
})

test('filter catalog: Russian has every string the SPA has', async () => {
  const en = JSON.parse(readFileSync(testUrl('../../crates/backroom/lang/panel/en.json'), 'utf8')).strings
  const ru = JSON.parse(readFileSync(testUrl('fixtures/catalog.ru.json'), 'utf8')).strings
  const missing = Object.keys(en).filter((key) => !(key in ru))
  assert.deepEqual(missing, [])
  for (const key of ['filter.preset_days', 'filter.done_results']) assert.deepEqual(Object.keys(ru[key]).sort(), ['few', 'many', 'one', 'other'], key)
})

// --- Polish: real-browser focus, panel arrows, search clear, retries -----------------------------

test('filter panels: a pill or the menu moves focus into the shown popover; the arrows, Home, End and Enter work its rows', async () => {
  const app = await mount('/resources/articles', filterUx(), emptyPage)
  const pill = app.$('[data-pin=status] button')
  await app.click(pill)
  const box = app.$('[role=dialog][aria-label=status]')
  assert.ok(box, 'the panel opened')
  // A browser won't focus inside a `visibility: hidden` box: it is shown before focus moves in.
  assert.equal(box.style.visibility, '', 'shown when focus moves in')
  const active = () => app.dom.window.document.activeElement
  assert.ok(box.contains(active()), 'focus is inside the panel, not on the pill')
  const rows = () => [...filterPanel(app).querySelectorAll('[data-panel-row]')]
  assert.ok(active().closest('[data-mode-switch]'), 'on the operator switch first')
  await press(app, 'ArrowDown')
  assert.ok(active() === rows()[0], '↓ enters the rows')
  await press(app, 'ArrowDown')
  assert.ok(active() === rows()[1])
  await press(app, 'End')
  assert.ok(active() === rows().at(-1), 'End: the last row')
  await press(app, 'ArrowDown')
  assert.ok(active() === rows()[0], '↓ wraps')
  await press(app, 'ArrowUp')
  assert.ok(active() === rows().at(-1), '↑ wraps')
  await press(app, 'Home')
  assert.ok(active() === rows()[0], 'Home: the first row')
  const enter = await press(app, 'Enter')
  assert.equal(enter.defaultPrevented, true)
  await sleep(50)
  assert.equal(shownSearch(app), '?filter[status][in]=draft', 'Enter checks a checkbox row')
  await press(app, 'Escape')
  assert.ok(app.$('[role=dialog][aria-label=status]') === null)

  // A date's presets: the first takes focus, ↓ steps, Enter picks.
  await addFilter(app, 'placed_at')
  assert.ok(filterPanel(app).contains(active()))
  assert.equal(active().textContent, rows()[0].textContent, 'the first preset has focus')
  await press(app, 'ArrowDown')
  assert.ok(active() === rows()[1])
  active().click()
  await sleep(50)
  assert.match(shownSearch(app), /filter\[placed_at\]\[within\]=/, 'the preset applied')
  assert.ok(app.dom.window.document.activeElement === menuSearch(app), 'back at the menu\'s search')
})

test('filter menu: an active filter\'s row says what it is set to; "+ Filter" names its F shortcut; ↓ and Enter pick from the search', async () => {
  const app = await mount('/resources/articles?filter[status][in]=draft', filterUx(), emptyPage)
  const add = app.$('button[aria-label="Add filter"]')
  assert.equal(add.getAttribute('title'), 'Add filter (F)')
  assert.equal(add.getAttribute('aria-keyshortcuts'), 'F')
  await press(app, 'f', app.dom.window.document.body, { code: 'KeyF' })
  assert.ok(app.dom.window.document.activeElement === menuSearch(app), 'F puts focus in the search')
  const row = (label) => app.$$('[role=menu] button').find((candidate) => candidate.querySelector('[data-row-label]')?.textContent === label)
  assert.equal(row('status').querySelector('[data-active-filter]')?.textContent, 'Draft', 'the active value beside it')
  assert.ok(row('title').querySelector('[data-active-filter]') === null, 'an unset filter shows nothing')
  await app.type(menuSearch(app), 'publ')
  await press(app, 'ArrowDown', menuSearch(app))
  await press(app, 'ArrowUp', menuSearch(app))
  await press(app, 'Enter', menuSearch(app))
  assert.equal(shownSearch(app), '?filter[status][in]=draft,published')
  assert.equal(row('status').querySelector('[data-active-filter]')?.textContent, 'Draft, Published')
  assert.ok(!row('status').querySelector('[data-active-filter] .rounded-full'), 'the value says it is set: no dot beside it')
})

test('list polish: "+ Filter" leads the filters, before the pinned slots and the added filters, so no filter ever moves it', async () => {
  const app = await mount('/resources/articles?filter[quantity][gt]=2&filter[title][contains]=a', filterUx({ quick: ['status'] }), emptyPage)
  const add = app.$('button[aria-label="Add filter"]')
  const chips = app.$$('[data-filter]')
  const pinned = chips.filter((chip) => chip.dataset.filter === 'status')
  const added = chips.filter((chip) => chip.dataset.filter !== 'status')
  assert.ok(pinned.length === 1 && added.length === 2, `one pinned slot and two added filters (${chips.map((chip) => chip.dataset.filter)})`)
  const FOLLOWING = 4
  assert.ok(chips.every((chip) => add.compareDocumentPosition(chip) & FOLLOWING), 'every filter, pinned or added, comes after "+ Filter"')
  const toolbar = app.$('[role=toolbar][aria-label="Filters"]')
  const stops = [...toolbar.querySelectorAll('[data-stop]')]
  assert.ok(stops[0] === add, 'it is the toolbar\'s first stop')
  assert.ok(stops.at(-1) === app.$('[data-stop=clear]'), 'and Clear its last')
  // → from "+ Filter" reaches the pinned slot, and ← comes back.
  add.focus()
  await press(app, 'ArrowRight', add)
  assert.ok(pinned[0].contains(app.dom.window.document.activeElement), '→ moves into the pinned slot')
  await press(app, 'ArrowLeft', app.dom.window.document.activeElement)
  assert.ok(app.dom.window.document.activeElement === add, '← comes back')
})

test('search boxes: a clear × shows while there is text, clears it and puts focus back', async () => {
  const app = await mount('/resources/articles?q=hello', filterUx(), emptyPage)
  const search = app.$('input[aria-label="Search"]')
  const clear = (scope) => scope.querySelector('button[aria-label="Clear search"]')
  const wrapper = search.parentElement
  assert.ok(clear(wrapper), 'the list search has text, and its ×')
  assert.match(search.className, /\bpr-8\b/, 'room for the × at its end')
  await app.click(clear(wrapper))
  assert.equal(search.value, '')
  assert.ok(app.dom.window.document.activeElement === search, 'focus back in the box')
  assert.equal(shownSearch(app), '', 'cleared at once')
  assert.ok(clear(wrapper) === null, 'no × without text')

  await app.click(app.$('button[aria-label="Add filter"]'))
  assert.ok(clear(menuSearch(app).parentElement) === null)
  await app.type(menuSearch(app), 'pub')
  await app.click(clear(menuSearch(app).parentElement))
  assert.equal(menuSearch(app).value, '')
  assert.ok(app.dom.window.document.activeElement === menuSearch(app))
  assert.ok(menuRow(app, 'title'), 'every filter again')
})

test('search boxes: a filter panel\'s search and the palette\'s clear and refocus too', async () => {
  const options = Array.from({ length: 9 }, (_, n) => `s${n}`)
  const app = await mount('/resources/articles', filterUx({ quick: [], extra: [field('stage', { type: 'string', enum: options }, { filterable: true, kind: 'enum' })] }), emptyPage)
  await addFilter(app, 'stage')
  const box = filterPanel(app).querySelector('input[type=search]')
  await app.type(box, 's1')
  const clear = box.parentElement.querySelector('button[aria-label="Clear search"]')
  assert.ok(clear)
  await app.click(clear)
  assert.equal(filterPanel(app).querySelector('input[type=search]').value, '')
  assert.ok(app.dom.window.document.activeElement === filterPanel(app).querySelector('input[type=search]'))
  assert.equal(filterPanel(app).querySelectorAll('input[type=checkbox]').length, 9)
  await press(app, 'Escape')

  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(100)
  const palette = app.$('input[role=combobox][aria-label="Search records and pages"]')
  assert.ok(palette, 'the palette')
  await app.type(palette, 'art')
  await app.click(palette.parentElement.querySelector('button[aria-label="Clear search"]'))
  assert.equal(palette.value, '')
  assert.ok(app.dom.window.document.activeElement === palette)
})

test('the action modal keeps a failure on screen, dimmed, while a retry runs, so it never shrinks and grows back', async () => {
  let replies = 0
  const { app, host } = await m32ModalApp((method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/import_feed') {
      replies++
      return replies === 3 ? { body: completed({ message: 'Imported.' }), delay: 300 } : { status: 500, body: { error: { code: 'server_error', message: `Feed down ${replies}.` } }, delay: replies === 1 ? 0 : 300 }
    }
    return undefined
  })
  host.runAction({ resource: 'articles', action: 'import_feed' })
  await m32Until(() => m32Dialog(app))
  await app.click(m32DialogButton(app, 'Import feed'))
  await m32Until(() => /Feed down 1/.test(m32Dialog(app).textContent))
  const banner = m32Dialog(app).querySelector('[data-action-error]')
  assert.ok(banner)
  m32DialogButton(app, 'Import feed').click()
  await sleep(100)
  assert.ok(m32Dialog(app).querySelector('[data-action-error]') === banner, 'the failure stays mounted while the retry runs')
  assert.match(banner.className, /opacity-60/, 'dimmed')
  assert.equal(banner.getAttribute('aria-busy'), 'true')
  await m32Until(() => /Feed down 2/.test(m32Dialog(app).textContent))
  assert.ok(m32Dialog(app).querySelector('[data-action-error]') === banner, 'the next failure replaces its text in place')
  assert.doesNotMatch(banner.className, /opacity-60/)
  m32DialogButton(app, 'Import feed').click()
  await sleep(100)
  assert.ok(m32Dialog(app).querySelector('[data-action-error]') === banner)
  await m32Until(() => !m32Dialog(app))
  assert.ok(m32Dialog(app) === null, 'a success closes it')
})

test('long enum badges fit without clipping at 7.5 rem, and selecting a row locks the pre-selection toolbar height', async () => {
  const fields = [
    field('id', { type: 'integer' }, { show_in_list: false }),
    field('title', { type: 'string' }, { show_in_list: true }),
    field(
      'status',
      { type: 'string', enum: ['draft', 'in_review', 'published'], oneOf: [{ const: 'draft', title: 'Draft' }, { const: 'in_review', title: 'Awaiting review' }, { const: 'published', title: 'Live' }] },
      { show_in_list: true, kind: 'enum', display: { type: 'badge', tones: [['in_review', 'info']] } },
    ),
    field('author', { type: 'string' }, { show_in_list: true }),
  ]
  const badgeApp = await mount('/resources/articles', m12Manifest({}, fields), () => page([{ id: 1, title: 'Field rules', status: 'in_review', author: 'Clara Laurent' }]), {
    before: (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 960 }),
  })
  const cols = badgeApp.$$('main table colgroup col').map((col) => Number.parseFloat(col.style.width))
  const names = badgeApp.$$('main table thead th').map((th) => th.textContent.trim())
  const statusCol = cols[names.findIndex((name) => name === 'status')]
  assert.ok(statusCol >= 9, `expected status badge col >= 9rem for "Awaiting review", got ${statusCol}rem`)

  // A wrapped filter toolbar (92px) must lock 92px on the very first bulk render even if the bulk bar itself is 48px tall.
  let currentHeight = 92
  const before = (window) => Object.defineProperty(window.HTMLElement.prototype, 'offsetHeight', {
    configurable: true,
    get() { return this.dataset?.toolbar !== undefined ? currentHeight : 0 },
  })
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), { before })
  const toolbar = app.$('[data-toolbar]')
  const rowBox = app.$('tbody input[type=checkbox]')
  assert.ok(rowBox, 'row checkbox present')
  currentHeight = 48
  await app.click(rowBox)
  assert.ok(app.$('[data-bulk]') !== null, 'bulk bar shown')
  assert.equal(toolbar.style.height, '92px', 'toolbar keeps its pre-selection height')
  await app.click(app.button('Clear selection'))
  assert.equal(toolbar.style.height, '', 'height released after clearing selection')

  // Clicking the padding area of the checkbox cell selects the row without opening it.
  const selectCell = rowBox.closest('td')
  assert.ok(selectCell)
  await app.click(selectCell)
  assert.equal(rowBox.checked, true, 'clicking around the checkbox selects the row')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'row did not navigate')
  await app.click(selectCell)
  assert.equal(rowBox.checked, false, 'clicking again unselects the row')
})
