// SPA tests: how values read: exact numbers, dates, times and durations.
import assert from 'node:assert/strict'
import { RECORD_ACTIONS, incidental, mount, page, record, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, addFilter, article, cacheApi, chartData, choose, completed, createdAs, field, filterPanel, fixture, fmt, group, i18nCore, keydown, lists, m10Manifest, m12Manifest, m8Manifest, m9Manifest, manifest, panelButton, press, recordReply, relatedList, roundThreeFields, roundThreeRow, typeIn, widgetItem, widgetSlot, withDashboard } from './fixtures.mjs'

test('large integer ids stay exact', async () => {
  const body = '{"data":[{"id":9007199254740993}],"page":1,"per_page":25,"total":1,"has_more":false,"has_more_exact":true,"total_exact":true,"labels":{}}'
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  const app = await mount('/resources/articles', schema, () => ({ body }))
  assert.ok(app.$$('a').some((link) => link.getAttribute('href') === '/admin/resources/articles/records/9007199254740993'))
})

test('integers beyond 2^53 round-trip exactly through key inputs and raw JSON', async () => {
  const created = await mount('/resources/articles/new', manifest({ fields: [field('id', { type: 'integer' }, { required: true })] }), createdAs({ data: { id: 1 } }))
  await created.type(created.fieldInput('id'), '9007199254740993')
  assert.equal(created.fieldInput('id').value, '9007199254740993')
  await created.submit()
  assert.deepEqual(created.raws, ['{"id":9007199254740993}'])

  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('meta', { type: 'object' }, { raw_json: true })] })
  const edited = await mount('/resources/articles/records/1/edit', schema, (method) =>
    method === 'GET' ? { body: '{"data":{"id":1,"meta":{"counter":9007199254740993,"title":"old"}},"labels":{},"version":"v1","actions":{}}' } : { body: { data: { id: 1 }, version: 'v1', links: {} } })
  const editor = edited.fieldInput('meta')
  await edited.type(editor, editor.value.split('old').join('new'))
  await edited.submit()
  assert.deepEqual(edited.raws, ['{"meta":{"counter":9007199254740993,"title":"new"}}'])
})

test('a day filter on a timestamp is a half-open range in the viewer’s timezone', async () => {
  const app = await mount('/resources/articles', m8Manifest(), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await addFilter(app, 'published_at')
  await app.click(panelButton(app, 'on'))
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  await app.type(input, '2026-12-02')
  assert.deepEqual(lists(app), ['/resources/articles'], 'nothing applies while typing')
  await press(app, 'Enter', input)
  const query = new URLSearchParams(lists(app).at(-1).split('?')[1])
  assert.equal(query.get('filter[published_at][gte]'), new Date(2026, 11, 2).toISOString())
  assert.equal(query.get('filter[published_at][lt]'), new Date(2026, 11, 3).toISOString())
  assert.match(app.$('[data-chip=published_at]').getAttribute('aria-label'), /^published_at on /, 'reads back as a day')
})

test('an exact-time chip opens with its own bound', async () => {
  const app = await mount('/resources/articles?filter%5Bpublished_at%5D%5Bgt%5D=2026-12-02T12%3A34%3A56Z', m8Manifest(), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('[data-chip=published_at] [data-values]'))
  assert.equal(filterPanel(app).querySelector('select[aria-label="Condition"]').value, 'gt')
  assert.equal(filterPanel(app).querySelector('input[aria-label="Value"]').value, '2026-12-02T12:34:56Z')
  assert.equal(panelButton(app, 'Exact time…').getAttribute('aria-pressed'), 'true')
})

test('calendar dates read as dates with the ISO date on hover', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('due', { type: 'string', format: 'date' }, { show_in_list: true, kind: 'date' })]
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: { data: [{ id: 1, due: '2026-12-03' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const due = app.$('tbody time')
  assert.equal(due?.getAttribute('datetime'), '2026-12-03')
  assert.equal(due?.textContent, new Date(2026, 11, 3).toLocaleDateString(undefined, { dateStyle: 'medium' }))
})

test('switching an exact-time filter to a day operator starts the value over', async () => {
  const app = await mount('/resources/articles?filter%5Bpublished_at%5D%5Bgt%5D=2026-12-02T12%3A34%3A56Z', m8Manifest(), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('[data-chip=published_at] [data-values]'))
  const before = lists(app).length
  await app.click(panelButton(app, 'on'))
  assert.ok(filterPanel(app), 'the panel is still open')
  assert.equal(filterPanel(app).querySelector('input[aria-label="Value"]').value, '')
  assert.equal(lists(app).length, before, 'an exact instant doesn\'t become a day by itself')
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  await app.type(input, '2026-12-02')
  await press(app, 'Enter', input)
  const query = new URLSearchParams(lists(app).at(-1).split('?')[1])
  assert.equal(query.get('filter[published_at][gte]'), new Date(2026, 11, 2).toISOString())
})

test('editing one exact bound keeps the other', async () => {
  const path = '/resources/articles?filter%5Bpublished_at%5D%5Bgte%5D=2026-12-02T12%3A00%3A00Z&filter%5Bpublished_at%5D%5Blt%5D=2026-12-02T13%3A00%3A00Z'
  const app = await mount(path, m8Manifest(), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('[data-chip=published_at] [data-values]'))
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  await app.type(input, '2026-12-02T12:30:00Z')
  await press(app, 'Enter', input)
  const query = new URLSearchParams(lists(app).at(-1).split('?')[1])
  assert.equal(query.get('filter[published_at][gte]'), '2026-12-02T12:30:00Z')
  assert.equal(query.get('filter[published_at][lt]'), '2026-12-02T13:00:00Z')
})

test('dates in the years 0–99 keep their year', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('due', { type: 'string', format: 'date' }, { show_in_list: true, kind: 'date' })]
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: { data: [{ id: 1, due: '0050-03-01' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const expected = new Date(2000, 2, 1)
  expected.setFullYear(50)
  assert.equal(app.$('tbody time')?.textContent, expected.toLocaleDateString(undefined, { dateStyle: 'medium' }))
})

test('wall-clock date-times and times read in the viewer\'s format, never shifted', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('launch_at', { type: 'string', format: 'date-time-local' }, { show_in_list: true, kind: 'date_time' }),
    field('opens_at', { type: 'string', format: 'time' }, { show_in_list: true, kind: 'time' }),
  ]
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: { data: [{ id: 1, launch_at: '2026-12-06T09:30:00', opens_at: '07:05:00' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const [launch, opens] = app.$$('tbody time')
  assert.equal(launch?.getAttribute('datetime'), '2026-12-06T09:30:00')
  assert.equal(launch?.textContent, new Date(2026, 11, 6, 9, 30).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }))
  assert.equal(opens?.textContent, new Date(2000, 0, 1, 7, 5).toLocaleTimeString(undefined, { timeStyle: 'short' }))
})

test('fractional seconds stay visible, and an impossible date is shown as written', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('launch_at', { type: 'string', format: 'date-time-local' }, { show_in_list: true, kind: 'date_time' }),
    field('opens_at', { type: 'string', format: 'time' }, { show_in_list: true, kind: 'time' }),
  ]
  const rows = [
    { id: 1, launch_at: '2026-12-06T09:30:00.250', opens_at: '09:30:00.250' },
    { id: 2, launch_at: '2026-12-06T09:30:00.750', opens_at: '09:30:00.750' },
    { id: 3, launch_at: '2026-02-31T09:30:00', opens_at: '07:05:00' },
  ]
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: { data: rows, page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const cells = app.$$('tbody time').map((time) => time.textContent)
  assert.notEqual(cells[0], cells[2], `${cells}`)
  assert.notEqual(cells[1], cells[3], `${cells}`)
  assert.match(cells[1], /250/)
  assert.match(cells[3], /750/)
  assert.equal(cells[4], '2026-02-31T09:30:00')
})

test('"New" from a related list fills the parent, keeping a large integer key exact', async () => {
  const app = await mount('/resources/comments/new?fill%5Barticle_id%5D=9007199254740993', m9Manifest(), (method, path) =>
    method === 'POST' ? { status: 201, body: { data: { id: 5, text: 'Hi', article_id: 1 }, version: 'v1', links: {} } } : incidental(method, path))
  await app.type(app.fieldInput('text'), 'Hi')
  await app.submit()
  assert.match(app.raws.at(-1), /"article_id":9007199254740993/)
})

test('numbers format exactly: minor units, percents, durations, and decimals beyond floats', async () => {
  const table = {
    kind: 'table',
    columns: [
      { key: 'money', label: 'Money', cell: { type: 'number', format: { type: 'currency', code: 'EUR', minor_units: true } } },
      { key: 'share', label: 'Share', cell: { type: 'number', format: fmt.percent(1) } },
      { key: 'took', label: 'Took', cell: { type: 'number', format: { type: 'duration', unit: 'seconds' } } },
      { key: 'big', label: 'Big', cell: { type: 'number', format: fmt.number() } },
      { key: 'iqd', label: 'IQD', cell: { type: 'number', format: { type: 'currency', code: 'IQD', minor_units: true } } },
      { key: 'kwd', label: 'KWD', cell: { type: 'number', format: { type: 'currency', code: 'KWD', minor_units: false } } },
      { key: 'jpy', label: 'JPY', cell: { type: 'number', format: { type: 'currency', code: 'JPY', minor_units: true } } },
    ],
    rows: [['__BIG_CENTS__', 0.25, 3725, '123456789012345678901234567890.5', 12345, '12.5', 1200]], empty_text: null,
  }
  const body = JSON.stringify({ data: widgetItem('t', table) }).replace('"__BIG_CENTS__"', '9007199254740993')
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('t', 'table')]), (method, path) => (path.startsWith('/widgets/t') ? { body } : incidental(method, path)))
  const cells = app.$$('[data-slot="t"] tbody td').map((cell) => cell.textContent)
  assert.match(cells[0], /90,071,992,547,409\.93/)
  assert.match(cells[1], /25\.0\s?%/)
  assert.match(cells[2], /1\s?h.*2\s?m.*5\s?s|1:02:05/)
  assert.match(cells[3], /123,456,789,012,345,678,901,234,567,890\.5/)
  assert.match(cells[4], /12\.345/, 'IQD has three minor digits (ISO 4217, as the server reads it)')
  assert.match(cells[5], /12\.500/, 'KWD in major units keeps its three digits, without a RangeError')
  assert.match(cells[6], /1,200/, 'JPY has no minor units')
  assert.doesNotMatch(cells[6], /12\.00/)
})

test('invalidating `order` leaves `order-items` alone (exact key segments)', async () => {
  const schema = m10Manifest()
  const [order, items] = schema.resources
  order.slug = 'order'
  order.related = [relatedList({ key: 'related.order-items.article_id', resource: 'order-items', field: 'article_id', label: 'Items' })]
  items.slug = 'order-items'
  items.fields.find((field) => field['x-admin'].name === 'article_id')['x-admin'].relation.target_resource = 'order'
  const app = await mount('/resources/order/records/1?tab=related.order-items.article_id', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') return { body: completed({ result: null, message: 'Published.', tone: 'positive', visit: null, download: null }) }
    if (path.startsWith('/resources/order-items')) return { body: { data: [{ id: 7, text: 'Line', article_id: 1 }], page: 1, per_page: 10, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } }
  })
  const itemCalls = () => app.calls.filter((call) => call.path.startsWith('/resources/order-items')).length
  assert.equal(itemCalls(), 1, 'the related list loaded')
  await app.click(app.button('Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  await sleep(200)
  assert.ok(app.writes().some((call) => call.path === '/resources/order/actions/publish'), 'a write on `order`')
  // The tab is a relation view of the written `order` (RESOURCE_KINDS has `relation`), so it
  // reads once more; `order-items`' own keys (another slug, never a prefix match) don't.
  assert.equal(itemCalls(), 2, 'the tab refreshes once, as a view of `order`')
  const cache = cacheApi(app)
  cache.mount(['list', 'order-items', '?q=x'], '/resources/order-items?q=x')
  cache.afterWrite('order')
  await sleep(100)
  assert.equal(app.calls.filter((call) => call.path === '/resources/order-items?q=x').length, 0, '`order-items` is not refetched')
})

test('a stacked bar total is summed exactly', async () => {
  const stacked = chartData({
    chart: 'bar', stacked: true,
    series: [{ key: 'a', label: 'A', values: ['9007199254740993', '1', '1'], tone: null }, { key: 'b', label: 'B', values: ['1', '1', '1'], tone: null }],
  })
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('s', 'chart')]), (method, path) => (path.startsWith('/widgets/s') ? { body: { data: widgetItem('s', stacked) } } : incidental(method, path)))
  const svg = app.$('[data-slot="s"] svg.ts-chart')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(50)
  const live = app.$('[data-slot="s"] .chart-view [role=status]')
  assert.match(live.textContent, /total 9,007,199,254,740,994/, live.textContent)
})

test('exact text is never rounded, durations keep fractions, and changes subtract exactly', async () => {
  const table = {
    kind: 'table',
    columns: [
      { key: 'n', label: 'N', cell: { type: 'number', format: fmt.number(2) } },
      { key: 'p', label: 'P', cell: { type: 'number', format: fmt.percent(1) } },
      { key: 'd', label: 'D', cell: { type: 'number', format: { type: 'duration', unit: 'seconds' } } },
      { key: 'ms', label: 'MS', cell: { type: 'number', format: { type: 'duration', unit: 'milliseconds' } } },
    ],
    rows: [['12.3456', '0.123456', '61.25', 1500]], empty_text: null,
  }
  const close = chartData({ categories: ['2026-12-01'], series: [{ key: 'v', label: 'Now', values: ['9007199254740993'], tone: null }], compare: { label: 'previous', values: ['9007199254740992'], value: null, change: null } })
  const schema = withDashboard(m10Manifest(), [widgetSlot('t', 'table'), widgetSlot('c', 'chart')])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/t')) return { body: { data: widgetItem('t', table) } }
    if (path.startsWith('/widgets/c')) return { body: { data: widgetItem('c', close) } }
    return incidental(method, path)
  })
  const cells = app.$$('[data-slot="t"] tbody td').map((cell) => cell.textContent)
  assert.match(cells[0], /12\.3456/, 'decimals pad but never cut exact digits')
  assert.match(cells[1], /12\.3456\s?%/)
  assert.match(cells[2], /1m 1\.25s|1:01\.25/)
  assert.match(cells[3], /1\.5s|0:01\.5/)
  const svg = app.$('[data-slot="c"] svg.ts-chart')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(50)
  const live = app.$('[data-slot="c"] .chart-view [role=status]').textContent
  assert.match(live, /\+<0\.1 %/, live)
  assert.doesNotMatch(live, /±0 %/)
})

// Integer tags are typed: whole-number tokens within the item's bounds, sent as
// numbers, deduplicated by value, and removed by index.
test('integer tags take whole numbers in range, send numbers, and remove a stored chip', async () => {
  const sizes = field('sizes', { type: ['array', 'null'], items: { type: 'integer', minimum: 0, maximum: 1000 }, uniqueItems: true }, { kind: 'tags' })
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), sizes]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  const window = app.dom.window
  const input = group(app, 'sizes').querySelector('input')
  const chips = () => app.$$('[data-field=sizes] [data-chip]').map((chip) => chip.textContent)
  for (const text of ['42', '42']) {
    await typeIn(app, input, text)
    await keydown(window, input, 'Enter')
  }
  assert.deepEqual(chips(), ['42'], 'no duplicate')
  for (const text of ['x', '4.5', '5000', '9007199254740993']) {
    await typeIn(app, input, text)
    await keydown(window, input, 'Enter')
    assert.deepEqual(chips(), ['42'], `${text} is refused`)
    assert.match(group(app, 'sizes').textContent, /Enter a whole number from 0 to 1,000\./, text)
  }
  await typeIn(app, input, '')
  await app.type(app.fieldInput('title'), 'T')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { title: 'T', sizes: [42] })
  const record = { id: 1, title: 'T', sizes: [42, 7] }
  const edit = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) =>
    method === 'PATCH' ? { body: { data: record, version: 'v2', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  await edit.click(group(edit, 'sizes').querySelector('button[aria-label="Remove 42"]'))
  assert.deepEqual(edit.$$('[data-field=sizes] [data-chip]').map((chip) => chip.textContent), ['7'])
  await edit.submit()
  assert.deepEqual(edit.writes()[0]?.body, { sizes: [7] })
})

test('a numeric param keeps every digit (a rule limit of 0.0001 is not rounded to 0)', async () => {
  const ru = await i18nCore({ locale: 'ru', name: 'Русский', strings: { 'validation.min': 'Не меньше {min}.' } })
  assert.equal(ru.serverText('At least 0.0001.', 'validation.min', { min: 0.0001 }), 'Не меньше 0,0001.')
  assert.equal(ru.serverText('At least 1e-21.', 'validation.min', { min: 1e-21 }), 'Не меньше 0,000000000000000000001.')
  const en = await i18nCore(null)
  assert.equal(en.t('chart.total_value', { value: 1234.5678 }), 'total 1,234.5678')
})

// ── Resource ergonomics ──────────────────────────────────────────────────────────────────────────

const m28aFields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
  field('avatar', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'image_url' } }),
  field('unsafe', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'image_url' } }),
  field('size', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'bytes' } }),
  field('views', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'compact' } }),
  field('stock', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'progress', max: 200 } }),
  field('seen', { type: 'string', format: 'date-time' }, { show_in_list: true, kind: 'timestamp', display: { type: 'relative' } }),
  field('state', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'badge', tones: [['ok', 'positive']] } }),
  field('note', { type: 'string' }, { show_in_list: true, kind: 'string', hints: { copyable: true, truncate: 5 } }),
  field('site', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'url' }, hints: { link_label: 'Website' } }),
  field('payload', { type: 'string' }, { kind: 'string', display: { type: 'code' }, hints: { code_lang: 'json' } }),
]
const m28aRow = (extra = {}) => ({
  id: 1,
  avatar: 'https://images.example.com/a.png',
  unsafe: 'javascript:alert(1)',
  size: 1258291,
  views: 12345,
  stock: 250,
  seen: new Date(Date.now() - 2 * 3600_000).toISOString(),
  state: 'ok',
  note: 'abcdefghij',
  site: 'https://example.com/about',
  payload: '{"a":1}',
  ...extra,
})

test('bytes and compact keep huge integers and long decimals exact in the title', async () => {
  const row = JSON.stringify(m28aRow({ size: 0, views: 'VIEWS' })).replace('"size":0', '"size":9007199254740993').replace('"VIEWS"', '"12345678901234567.89"')
  const body = `{"data":[${row}],"page":1,"per_page":25,"total":1,"has_more":false,"has_more_exact":true,"total_exact":true,"labels":{}}`
  const app = await mount('/resources/articles', manifest({ fields: m28aFields() }), () => ({ body }))
  const titled = (title) => app.$$('main span.tabular-nums').find((span) => span.getAttribute('title') === title)
  const size = titled('9007199254740993')
  assert.ok(size, 'the exact byte count is the title')
  assert.match(size.textContent, /PiB$/, size.textContent)
  const views = titled('12345678901234567.89')
  assert.ok(views, 'the exact decimal is the title')
  assert.doesNotMatch(views.textContent, /NaN|Infinity/, views.textContent)
  assert.ok(views.textContent.length < 12, views.textContent)
})

test('images at safe URLs, bytes, compact numbers, bars, relative times, string badges and cell hints', async () => {
  const copied = []
  const rows = [m28aRow(), m28aRow({ id: 2, avatar: '/media/b.png', state: 'new', unsafe: '//evil.example.com/x.png' })]
  const app = await mount('/resources/articles', manifest({ fields: m28aFields() }), () => ({ body: { data: rows, page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), {
    before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async (text) => void copied.push(text) }, configurable: true }),
  })
  const images = app.$$('img[data-image-url]')
  assert.deepEqual(images.map((image) => image.getAttribute('src')), ['https://images.example.com/a.png', '/media/b.png'], 'only safe URLs load')
  for (const image of images) {
    assert.equal(image.getAttribute('referrerpolicy'), 'no-referrer')
    assert.equal(image.getAttribute('loading'), 'lazy')
    assert.equal(image.getAttribute('width'), '32')
    assert.equal(image.getAttribute('alt'), image.getAttribute('src'))
  }
  const main = app.$('main').textContent
  assert.match(main, /javascript:alert\(1\)/, 'an unsafe URL is text')
  assert.match(main, /\/\/evil\.example\.com\/x\.png/)
  assert.match(main, /1\.2 MiB/)
  assert.match(main, /12\.3K/)
  const bar = app.$('[data-progress] [role=progressbar] span')
  assert.equal(bar.style.width, '100%', 'clamped to a full bar')
  assert.match(app.$('[data-progress]').textContent, /250/)
  assert.match(main, /2 hours ago/)
  const badges = app.$$('main span').filter((span) => span.textContent === 'ok' || span.textContent === 'new')
  assert.match(badges.find((badge) => badge.textContent === 'ok').className, /text-positive/, 'a declared tone')
  assert.match(badges.find((badge) => badge.textContent === 'new').className, /text-muted-foreground/, 'neutral without one')
  const cut = app.$$('main span').filter((span) => span.textContent === 'abcde…').at(-1)
  assert.equal(cut.title, 'abcdefghij', 'the full value as the title')
  const site = app.$$('main a').find((link) => link.textContent === 'Website')
  assert.equal(site.getAttribute('href'), 'https://example.com/about')
  const copy = app.$('button[data-copy]')
  assert.equal(copy.getAttribute('aria-label'), 'Copy note')
  await app.click(copy)
  assert.deepEqual(copied, ['abcdefghij'])
  assert.equal(app.location?.pathname ?? app.dom.window.location.pathname, '/admin/resources/articles', 'the copy button never opens the row')

  const record = await mount('/resources/articles/records/1', manifest({ fields: m28aFields() }), () => recordReply(m28aRow()))
  const preview = record.$('img[data-image-url]')
  assert.match(preview.className, /max-w-\[320px\]/, 'a preview on the record')
  assert.equal(preview.getAttribute('width'), null)
  const code = record.$('[data-code-lang=json]')
  assert.ok(code, 'the language labels the block')
  assert.equal(code.querySelector('code').dataset.lang, 'json')
  assert.equal(code.querySelector('code').textContent, '{"a":1}')
})

test('no anchor inside a field link, truncation on enums and Markdown, and exact link titles', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('docs', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' } }),
    field('summary', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' }, hints: { truncate: 5 } }),
    field('stage', { type: 'string', enum: ['paid', 'open'] }, { kind: 'enum', show_in_list: true, hints: { truncate: 2 } }),
    field('contact', { type: 'string' }, { kind: 'string', display: { type: 'email' }, hints: { truncate: 4 } }),
  ] })
  const row = { id: 1, docs: 'See [Documentation](https://docs.example.com)', summary: '**Bold** and more', stage: 'paid', contact: 'someone@example.com' }
  const reply = { ...recordReply(row) }
  reply.body = { ...reply.body, links: { 1: { docs: { href: '/admin/resources/articles/records/2', external: false, spa: '/resources/articles/records/2' }, contact: { href: 'https://crm.example.com/1', external: true, spa: null } } } }
  const app = await mount('/resources/articles/records/1', schema, () => reply)
  assert.equal(app.$$('main a a').length, 0, 'no anchor inside an anchor')
  const docs = app.$$('main a').find((link) => link.getAttribute('href') === '/admin/resources/articles/records/2')
  assert.ok(docs, 'the field link')
  assert.match(docs.textContent, /Documentation/)
  assert.equal(app.$$('main a').filter((link) => link.getAttribute('href') === 'https://docs.example.com').length, 0, 'the Markdown link is text inside the field link')
  const summary = app.$$('main span[title]').find((span) => span.getAttribute('title') === '**Bold** and more')
  assert.ok(summary, 'a cut Markdown value keeps the whole value as its title')
  assert.equal(summary.textContent, '**Bol…')
  const stage = app.$$('main span[title]').find((span) => span.getAttribute('title') === 'Paid')
  assert.ok(stage, 'a cut enum keeps its whole label as the title')
  assert.match(stage.textContent, /^Pa…$/)
  const contact = app.$$('main a').find((link) => link.getAttribute('href') === 'https://crm.example.com/1')
  assert.equal(contact.getAttribute('title'), 'someone@example.com', 'the link itself carries the title')
  assert.match(contact.textContent, /^some…/)
})

test('bytes, compact and progress keep big integers exact', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
    field('views', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'compact' } }),
    field('stock', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'progress', max: 10 } }),
  ]
  const raw = '{"data":[{"id":1,"views":9007199254740993,"stock":9007199254740993}],"page":1,"per_page":25,"total":1,"has_more":false,"has_more_exact":true,"total_exact":true,"labels":{}}'
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: raw }))
  assert.match(app.$('main').textContent, /9,007\.2T/)
  assert.match(app.$('[data-progress]').textContent, /9,007,199,254,740,993/, 'the bar\'s text is exact')
})

test('craft: a list\'s column widths are plain lengths, the spare width going to text and little to figures, badges and dates', async () => {
  // As on the demo's orders: the product is its record's name, read through the order's product id,
  // and the rows have checkboxes for its bulk actions.
  const product = field('product', { type: 'string' }, { show_in_list: true, via: { resource: 'products', field: 'product_id', hops: 1 } })
  const fields = [...roundThreeFields().map((one) => (one['x-admin'].name === 'product' ? product : one)), field('placed_on', { type: 'string', format: 'date' }, { show_in_list: true, kind: 'date' })]
  const widths = async (px) => {
    const app = await mount('/resources/articles', m12Manifest({ actions: [actionEntry()] }, fields), () => page([{ ...roundThreeRow, placed_on: '2026-12-01' }]), {
      before: (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => px }),
    })
    const cols = app.$$('main table colgroup col').map((col) => col.style.width)
    // A fixed-layout table ignores a column width that mixes a length and a percentage and splits
    // the row evenly, so the widths must come out as plain lengths.
    assert.ok(cols.every((width) => /^\d+(\.\d+)?rem$/.test(width)), `plain lengths only: ${cols.join(' | ')}`)
    const sum = cols.reduce((total, width) => total + Number.parseFloat(width), 0)
    assert.ok(sum <= px / 16 && sum > px / 16 - 1, `the columns fill the ${px} px card and no more: ${sum} rem`)
    const names = app.$$('main table thead th').map((th) => th.textContent.trim())
    return Object.fromEntries(names.map((name, index) => [name, Number.parseFloat(cols[index])]))
  }
  // An order list's card at 1280 px: plain text steps aside rather than every product name clipping.
  const tight = await widths(960)
  assert.equal(tight.domain, undefined, `the least important text column steps aside: ${JSON.stringify(tight)}`)
  assert.ok(tight.product >= 11.5, `the product name gets the room: ${JSON.stringify(tight)}`)
  for (const name of ['quantity', 'total', 'status', 'placed_on']) assert.ok(tight[name] < 8, `${name} stays compact: ${JSON.stringify(tight)}`)
  // With room for every column, the spare width still goes to text.
  const wide = await widths(1200)
  assert.ok(wide.domain > 0, 'every column shows')
  for (const name of ['quantity', 'total', 'status', 'placed_on']) assert.ok(wide[name] < 8.5, `${name} stays compact: ${JSON.stringify(wide)}`)
  assert.ok(wide.product > 1.5 * wide.placed_on && wide.title > wide.product, `the text gets the room: ${JSON.stringify(wide)}`)
})

test('craft: a list gives its spare width to text, not to figures, flags, badges or dates', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { columnGrowth } = app.dom.window.__backroomPresentation
  const columns = {
    title: [field('title', { type: 'string' }), true],
    code: [field('number', { type: 'string' }, { display: { type: 'code' } }), true],
    product: [field('product', { type: 'string' }, { via: { resource: 'products', field: 'product_id', hops: 1 } }), false],
    text: [field('note', { type: 'string' }), false],
    tags: [field('tags', { type: 'array' }, { kind: 'many', relation_kind: 'many' }), false],
    quantity: [field('quantity', { type: 'integer' }, { kind: 'integer' }), false],
    total: [field('total', { type: 'integer' }, { kind: 'integer', display: { type: 'currency' } }), false],
    active: [field('active', { type: 'boolean' }, { kind: 'bool' }), false],
    status: [field('status', { type: 'string', enum: ['draft', 'live'] }, { kind: 'enum', display: { type: 'badge' } }), false],
    placed_on: [field('placed_on', { type: 'string', format: 'date' }, { kind: 'date' }), false],
  }
  const growth = Object.fromEntries(Object.entries(columns).map(([name, [schema, title]]) => [name, columnGrowth(schema, title)]))
  // The Orders list: an order number, a status, a product, a quantity, a total and a date.
  const orders = ['code', 'status', 'product', 'quantity', 'total', 'placed_on']
  const sum = orders.reduce((total, name) => total + growth[name], 0)
  assert.ok(growth.product / sum > 0.6, `the product name takes most of the spare width: ${JSON.stringify(growth)}`)
  assert.ok(growth.quantity / sum < 0.05 && growth.total / sum < 0.05, 'figures barely grow past their minimum')
  assert.equal(growth.active, 0, 'a flag never grows')
  assert.ok(growth.status <= 0.15 && growth.placed_on <= 0.2, 'a badge and a date show whole at their minimum')
  assert.ok(growth.title > growth.product && growth.product >= growth.text && growth.tags >= growth.text, 'text, names and tags share the rest')
  assert.ok(growth.code < growth.title / 4, 'an order number is a short code, not a long title')
})

test('a panel link from a tool reply opens the list the tool read', async () => {
  const schema = m8Manifest({
    views: [{ name: 'recent', label: 'Recent', help: null, badge: null, count: false }],
    filters: [{ name: 'in_warehouse', label: 'Warehouse', help: null, input_schema: { type: 'string' } }],
  })
  const empty = (method, path) =>
    path.startsWith('/resources/articles/views') ? { body: { data: [{ name: 'recent', count: 0, exact: true }] } } : incidental(method, path)
  let checked = 0
  for (const vector of fixture('panel-urls.json').lists) {
    if (!vector.path || !vector.api) continue
    const app = await mount(vector.path.replace(/^\/admin/, ''), schema, empty)
    const [first] = lists(app)
    const sent = [...new URLSearchParams(first.split('?')[1] ?? '')].filter(([key]) => !['page', 'per_page', 'fields', 'count'].includes(key))
    assert.deepEqual(sent, vector.api, vector.name)
    checked++
  }
  assert.ok(checked >= 5, 'the vectors reach the list')
})

test('a cut text reads whole on the record with Show more, and an image that fails to load shows a quiet mark', async () => {
  const record = await mount('/resources/articles/records/1', manifest({ fields: m28aFields() }), () => recordReply(m28aRow()))
  const cut = record.$('[data-cut-text]')
  assert.ok(cut, 'the record offers the whole text')
  const toggle = cut.querySelector('button')
  assert.equal(toggle.getAttribute('aria-expanded'), 'false')
  assert.equal(cut.firstElementChild.textContent, 'abcde…', 'cut as everywhere at first')
  assert.equal(cut.firstElementChild.title, 'abcdefghij')
  assert.equal(toggle.textContent, 'Show more')
  await record.click(toggle)
  assert.equal(cut.firstElementChild.textContent, 'abcdefghij')
  assert.equal(toggle.getAttribute('aria-expanded'), 'true')
  assert.equal(toggle.textContent, 'Show less')
  assert.equal(record.dom.window.location.pathname, '/admin/resources/articles/records/1', 'the toggle opens nothing')

  const preview = record.$('img[data-image-url]')
  preview.dispatchEvent(new record.dom.window.Event('error'))
  await sleep(20)
  assert.ok(record.$('img[data-image-url]') === null, 'no broken image')
  const failed = record.$('[data-image-failed]')
  assert.ok(failed && failed.textContent === 'https://images.example.com/a.png', 'the address, on one cut line')
  assert.match(failed.querySelector('span').className, /truncate/)

  // In a list the cut stays a cut (the title has the whole), and a failed thumbnail keeps its box.
  const list = await mount('/resources/articles', manifest({ fields: m28aFields() }), () => ({ body: { data: [m28aRow()], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  assert.ok(list.$('[data-cut-text]') === null)
  list.$('img[data-image-url]').dispatchEvent(new list.dom.window.Event('error'))
  await sleep(20)
  const thumb = list.$('[data-image-failed]')
  assert.match(thumb.className, /size-8/, 'the thumbnail\'s own box')
  assert.equal(thumb.getAttribute('aria-label'), 'https://images.example.com/a.png')
})
