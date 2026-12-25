// SPA tests: the list's shape (row tones, groups and their picker, column totals) on the index
// and on a relation tab.
import assert from 'node:assert/strict'
import { countOf, incidental, isCount, listBody, mount, sleep, test } from './harness.mjs'
import { actionEntry, chartData, field, go, manifest, relatedList, resourceEntry, waitFor } from './fixtures.mjs'

const rows = () => [
  { id: 1, title: 'Anvil', status: 'new', owner_id: 7, total: '10.50' },
  { id: 2, title: 'Bolt', status: 'new', owner_id: 8, total: '2.00' },
  { id: 3, title: 'Cog', status: 'paid', owner_id: null, total: '1.25' },
]

/** Orders (slug `articles`): a status enum, an owner relation and a summed total; grouped by status at home. */
function orders({ summary = 'sum', home = '?group_by=status', actions = [actionEntry()] } = {}) {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true }),
      field('status', { type: 'string', oneOf: [{ const: 'new', title: 'New' }, { const: 'paid', title: 'Paid' }] }, { show_in_list: true, filterable: true }),
      field('owner_id', { type: ['integer', 'null'] }, { show_in_list: true, kind: 'relation', filterable: true, relation: { target_resource: 'articles', display_field: 'title' } }),
      field('total', { type: 'string', format: 'decimal' }, { show_in_list: true, kind: 'decimal', ...(summary ? { summary } : {}) }),
    ],
  })
  Object.assign(schema.resources[0], {
    title_field: 'title',
    home,
    // A bulk action by default: the rows have their checkboxes, as an orders list does.
    actions,
    group_by: [{ field: 'status', units: [] }, { field: 'owner_id', units: [] }, { field: 'placed_on', units: ['day', 'week', 'month'] }],
  })
  return schema
}

const groupsBy = (by, items) => ({ by, unit: null, descending: false, items })
const statusGroups = () => groupsBy('status', [
  { key: 'new', from: 0, len: 2, count: 12 },
  { key: 'paid', from: 2, len: 1, count: 1, summaries: { total: { op: 'sum', value: '1.25' } } },
])
const listOf = (extra = {}) => ({ body: listBody(rows(), { has_more: false, has_more_exact: true, total_exact: true, labels: { owner_id: { 7: 'Ann' } }, ...extra }) })
const isList = (path) => /^\/resources\/articles(\?|$)/.test(path)
const lists = (app) => app.calls.filter((call) => call.method === 'GET' && isList(call.path)).map((call) => call.path)
const counts = (app) => app.calls.filter((call) => isCount(call.path)).map((call) => call.path)
const bodyRows = (app) => app.$$('main tbody[data-swap] > tr')
const headers = (app) => app.$$('main tbody[data-swap] > tr[data-group]')
const where = (app) => (app.dom.window.location.pathname + app.dom.window.location.search).replace(/^\/admin/, '')
const visit = async (app, path) => {
  app.dom.window.history.pushState({}, '', `/admin${path}`)
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(100)
}

test('a toned row is marked by an icon and its label, not by colour alone', async () => {
  const tones = { 2: { tone: 'warning', label: 'Overdue' } }
  const app = await mount('/resources/articles', orders(), (method, path) => (isList(path) ? listOf({ tones }) : incidental(method, path)))
  const [first, second] = bodyRows(app)
  assert.equal(first.dataset.tone, undefined)
  assert.equal(second.dataset.tone, 'warning')
  const mark = second.querySelector('[data-tone-mark]')
  assert.ok(mark !== null, 'the title cell starts with the mark')
  assert.ok(mark.querySelector('svg[aria-hidden]') !== null, 'an icon whose shape names the tone')
  assert.equal(mark.getAttribute('title'), 'Overdue')
  // A screen reader hears "Overdue: Bolt".
  assert.equal(mark.closest('td').textContent, 'Overdue: Bolt')
  assert.ok(mark.querySelector('.sr-only').classList.contains('max-sm:not-sr-only'), 'a phone shows the label as a pill')
  assert.ok(first.querySelector('[data-tone-mark]') === null)
})

test('group headers lead each run with its label and count, and collapse their rows', async () => {
  const app = await mount('/resources/articles?group_by=status', orders(), (method, path) => (isList(path) ? listOf({ groups: statusGroups() }) : incidental(method, path)))
  const shape = bodyRows(app).map((tr) => (tr.dataset.group !== undefined ? `# ${tr.textContent}` : tr.querySelector('a').textContent))
  assert.deepEqual(shape, ['# New12 rows', 'Anvil', 'Bolt', '# Paid1 rowSum of total: 1.25', 'Cog'])
  const [header] = headers(app)
  const th = header.querySelector('th')
  assert.equal(th.getAttribute('scope'), 'colgroup')
  assert.equal(Number(th.getAttribute('colspan')), bodyRows(app)[1].children.length, 'across every column, the actions column included')
  const button = header.querySelector('button[aria-expanded]')
  assert.equal(button.getAttribute('aria-expanded'), 'true')
  await app.click(button)
  assert.equal(button.getAttribute('aria-expanded'), 'false')
  assert.deepEqual(bodyRows(app).map((tr) => tr.hidden), [false, true, true, false, false])
  // Select all on the page leaves the collapsed rows alone.
  await app.click(app.$('main thead input[type=checkbox]'))
  assert.deepEqual(bodyRows(app).filter((tr) => tr.dataset.group === undefined).map((tr) => tr.querySelector('input[type=checkbox]').checked), [false, false, true])
  assert.equal(app.$('main thead input[type=checkbox]').checked, true, 'every row a person can see is selected')
  await app.click(button)
  assert.deepEqual(bodyRows(app).map((tr) => tr.hidden), [false, false, false, false, false])
  // On a phone the header wraps, its totals on a line of their own.
  const paid = headers(app)[1].querySelector('th')
  for (const name of ['max-sm:h-auto', 'max-sm:whitespace-normal']) assert.ok(paid.classList.contains(name), name)
  assert.ok(paid.querySelector('[data-group-totals]').classList.contains('max-sm:flex-wrap'))
})

test('collapsing a run hides that run only, whatever its key and whether the key is read', async () => {
  // Two runs share a key, and the rows carry no key the reader may read.
  const groups = groupsBy('status', [{ key: 'new', from: 0, len: 1, count: 2 }, { key: 'paid', from: 1, len: 1, count: 1 }, { key: 'new', from: 2, len: 1, count: 2 }])
  const keyless = rows().map(({ id, ...row }) => row)
  const app = await mount('/resources/articles?group_by=status', orders(), (method, path) => (isList(path) ? { body: listBody(keyless, { has_more: false, has_more_exact: true, total_exact: true, groups }) } : incidental(method, path)))
  await app.click(headers(app)[0].querySelector('button[aria-expanded]'))
  assert.deepEqual(bodyRows(app).map((tr) => tr.hidden), [false, true, false, false, false, false])
  assert.equal(headers(app)[2].querySelector('button[aria-expanded]').getAttribute('aria-expanded'), 'true')
})

test('a refetch that moves another run to a collapsed run\'s place leaves it open', async () => {
  // Runs A(0), B(1..2), C(3), D(4): C is collapsed, then a write deletes A's only row.
  const before = groupsBy('status', [{ key: 'a', from: 0, len: 1, count: 1 }, { key: 'b', from: 1, len: 2, count: 2 }, { key: 'c', from: 3, len: 1, count: 1 }, { key: 'd', from: 4, len: 1, count: 1 }])
  const after = groupsBy('status', [{ key: 'b', from: 0, len: 2, count: 2 }, { key: 'c', from: 2, len: 1, count: 1 }, { key: 'd', from: 3, len: 1, count: 1 }])
  const five = ['a', 'b', 'b', 'c', 'd'].map((status, index) => ({ id: index + 1, title: `r${index + 1}`, status, owner_id: null, total: '1.00' }))
  let listed = 0
  const app = await mount('/resources/articles?group_by=status', orders(), (method, path) => {
    if (!isList(path)) return incidental(method, path)
    listed++
    const body = listed > 1 ? { data: five.slice(1), groups: after } : { data: five, groups: before }
    return { body: listBody(body.data, { has_more: false, has_more_exact: true, total_exact: true, groups: body.groups }) }
  })
  await app.click(headers(app)[2].querySelector('button[aria-expanded]'))
  assert.deepEqual(bodyRows(app).filter((tr) => !tr.dataset.group).map((tr) => tr.hidden), [false, false, false, true, false])
  app.dom.window.__backroomCache.afterWrite('articles')
  await waitFor(() => headers(app).length === 3)
  // D now starts where C did, and stays open.
  assert.equal(headers(app)[2].querySelector('button[aria-expanded]').getAttribute('aria-expanded'), 'true')
  assert.ok(bodyRows(app).filter((tr) => !tr.dataset.group).every((tr) => !tr.hidden))
})

test('a relation group reads its label, else its key, and an empty group says so; page 2 repeats its header', async () => {
  const groups = groupsBy('owner_id', [{ key: 7, from: 0, len: 1, count: 1 }, { key: 8, from: 1, len: 1, count: null }, { key: null, from: 2, len: 1, count: 4 }])
  const app = await mount('/resources/articles?group_by=owner_id&page=2', orders(), (method, path) => (isList(path) ? listOf({ groups, page: 2 }) : incidental(method, path)))
  assert.deepEqual(headers(app).map((tr) => tr.textContent), ['Ann1 row', '8', 'Empty4 rows'])
})

test('the picker writes group_by on page 1, the home link opens grouped, and Explore leaves it out', async () => {
  const schema = orders()
  schema.resources[0].abilities.explore = { measures: ['count'], dimensions: [{ field: 'status', kind: 'enum', split: true }], units: ['day'], ranges: ['all'] }
  const aggregate = {
    body: {
      data: {
        id: 'aggregate:articles', kind: 'metric', title: 'Number of articles', resource: 'articles', metric: null, range: 'all', ranges: [],
        period: { start: '2026-11-11', end: '2026-12-10', timezone: 'UTC' }, computed_at: '2026-12-10T10:00:00Z', cached: false, data: chartData({ with_table: true }),
      },
    },
  }
  const isAggregate = (path) => path.split('?')[0] === '/resources/articles/aggregate'
  const app = await mount('/', schema, (method, path) => (isAggregate(path) ? aggregate : isList(path) ? listOf() : incidental(method, path)))
  go(app, 'Articles')
  await waitFor(() => lists(app).length > 0)
  assert.match(lists(app)[0], /[?&]group_by=status(&|$)/, 'the sidebar opens the list grouped')
  assert.equal(where(app), '/resources/articles?group_by=status')
  await waitFor(() => app.$('button[data-group-menu]') !== null)
  await app.click(app.$('button[data-group-menu]'))
  const items = app.$$('[role=menu] [role=menuitemradio]').map((item) => item.textContent)
  assert.deepEqual(items, ['No grouping', 'status', 'owner_id', 'placed_onDay', 'placed_onWeek', 'placed_onMonth'])
  await app.click(app.$$('[role=menu] [role=menuitemradio]').find((item) => item.textContent === 'placed_onWeek'))
  await sleep(100)
  assert.equal(where(app), '/resources/articles?group_by=placed_on%3Aweek')
  assert.match(lists(app).at(-1), /[?&]group_by=placed_on%3Aweek(&|$)/)
  // The count's key leaves the grouping out: it doesn't change the count.
  assert.ok(counts(app).every((path) => !path.includes('group_by')), counts(app).join(' | '))
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Explore'))
  await waitFor(() => app.calls.some((call) => isAggregate(call.path)))
  assert.ok(!where(app).includes('group_by'), where(app))
  assert.ok(app.calls.filter((call) => isAggregate(call.path)).every((call) => !call.path.includes('group_by')))
})

test('the totals row waits for the count, then shows each listed summary, or a dash when the total is not exact', async () => {
  let exact = true
  const schema = orders()
  schema.resources[0].totals = { mode: 'up_to', cap: 1000 }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (isCount(path)) return { body: { total: 3, exact, ...(exact ? { summaries: { total: { op: 'sum', value: '13.75' } } } : { summaries: {} }) }, delay: 300 }
    return isList(path) ? listOf() : incidental(method, path)
  }, { settle: 100 })
  const cell = () => app.$('main tfoot [data-summary=total]')
  assert.ok(cell().querySelector('.skeleton') !== null, 'a skeleton while the count loads')
  await waitFor(() => /13\.75/.test(cell().textContent))
  assert.match(cell().textContent, /Sum of total: 13\.75/)
  assert.equal(app.$('main tfoot th[scope=row]').textContent, 'Totals')
  assert.match(counts(app)[0], /[?&]with=summaries(&|$)/)
  exact = false
  await visit(app, '/resources/articles?q=x')
  await waitFor(() => counts(app).length === 2 && !/13\.75/.test(cell().textContent), 2000)
  await sleep(400)
  const dash = cell().querySelector('[title]')
  assert.equal(dash.getAttribute('title'), 'Over 1,000 rows; not totalled.')
})

test("a total the server didn't count says so without a cap", async () => {
  const app = await mount('/resources/articles', orders(), (method, path) => {
    if (isCount(path)) return { body: { total: 3, exact: false, summaries: {} } }
    return isList(path) ? listOf() : incidental(method, path)
  })
  await waitFor(() => app.$('main tfoot [data-summary=total] [title]') !== null)
  assert.equal(app.$('main tfoot [data-summary=total] [title]').getAttribute('title'), 'Not totalled.')
})

test('totals read as numbers, never as cells', async () => {
  const schema = manifest({
    fields: [
      field('stock', { type: 'integer' }, { show_in_list: true, kind: 'integer', summary: 'sum', display: { type: 'progress', max: 500 }, hints: { copyable: true } }),
      field('weight', { type: ['number', 'null'] }, { show_in_list: true, kind: 'float', summary: 'avg' }),
      field('price', { type: 'string', format: 'decimal' }, { show_in_list: true, kind: 'decimal', summary: 'max', display: { type: 'currency', code: 'EUR', minor_units: false } }),
    ],
  })
  // A bulk action: the checkbox column is the only one before the first total.
  schema.resources[0].actions = [actionEntry()]
  const summaries = { stock: { op: 'sum', value: 1234567 }, weight: { op: 'avg', value: 3.3333333333333335 }, price: { op: 'max', value: '1250.5' } }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (isCount(path)) return { body: { total: 2, exact: true, summaries } }
    return isList(path) ? { body: listBody([{ id: 1, stock: 400, weight: 1, price: '1250.5' }, { id: 2, stock: 1234167, weight: 2, price: '3.00' }], { has_more: false, has_more_exact: true, total_exact: true }) } : incidental(method, path)
  })
  const cell = (name) => app.$(`main tfoot [data-summary=${name}]`)
  await waitFor(() => /1,234,567/.test(cell('stock')?.textContent ?? ''))
  assert.ok(app.$('main tfoot [role=progressbar]') === null, 'no bar pinned at its maximum')
  assert.ok(app.$('main tfoot button') === null, 'no copy button')
  assert.match(cell('weight').textContent, /3\.33$/)
  assert.match(cell('price').textContent, /€1,250\.50$/)
  // The first column is summed: the row header's word stays for screen readers only.
  assert.ok(app.$('main tfoot th[scope=row] span').classList.contains('sm:sr-only'))
  assert.equal(app.$('main tfoot th[scope=row]').textContent, 'Totals')
})

test('a narrow toolbar names Group by and Columns by their icons, so a filter chip keeps it on one row', async () => {
  const app = await mount('/resources/articles', orders(), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  await waitFor(() => app.$('button[data-group-menu]') !== null)
  const bar = app.$('[data-toolbar] > div')
  assert.ok(bar.classList.contains('@container'), 'the buttons read the toolbar\'s width, not the window\'s')
  const group = app.$('button[data-group-menu]')
  const columns = app.$('[data-toolbar] button[aria-label=Columns]')
  for (const [button, label] of [[group, 'Group by'], [columns, 'Columns']]) {
    assert.ok(button.classList.contains('h-8') && button.classList.contains('@max-5xl:w-8') && button.classList.contains('@max-5xl:px-0'), `${label}: a square h-8 icon button in a narrow toolbar`)
    const word = [...button.querySelectorAll('span')].find((span) => span.textContent === label)
    assert.ok(word, `${label}: the word is still the button's name`)
    assert.ok(word.classList.contains('sr-only') && word.classList.contains('@5xl:not-sr-only'), `${label}: shown only where the toolbar has room`)
    assert.equal(button.getAttribute('title'), label, `${label}: a pointer can still read it`)
  }
})

test('a total is never cut: its operation sits above the figure, is said once, and a phone lists every total', async () => {
  const schema = manifest({
    fields: [
      field('title', { type: 'string' }, { show_in_list: true }),
      field('quantity', { type: 'integer' }, { show_in_list: true, kind: 'integer', summary: 'sum' }),
      field('total', { type: 'string', format: 'decimal' }, { show_in_list: true, kind: 'decimal', summary: 'sum', display: { type: 'currency', code: 'EUR', minor_units: false } }),
    ],
  })
  schema.resources[0].title_field = 'title'
  const summaries = { quantity: { op: 'sum', value: 6117 }, total: { op: 'sum', value: '303264.6' } }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (isCount(path)) return { body: { total: 2, exact: true, summaries } }
    return isList(path) ? { body: listBody([{ id: 1, title: 'A', quantity: 1, total: '1.00' }], { has_more: false, has_more_exact: true, total_exact: true }) } : incidental(method, path)
  })
  const cell = (name) => app.$(`main tfoot [data-summary=${name}]`)
  await waitFor(() => /303,264\.60/.test(cell('total')?.textContent ?? ''))
  for (const name of ['quantity', 'total']) {
    const td = cell(name)
    assert.ok(!td.classList.contains('truncate') && !td.classList.contains('overflow-hidden'), `${name}: nothing clips the figure`)
    assert.ok(td.classList.contains('whitespace-nowrap'), `${name}: the figure stays on one line`)
    // The word is drawn from an attribute on its own line, hidden from screen readers.
    const word = td.querySelector('[data-op]')
    assert.equal(word.getAttribute('data-op'), 'Sum')
    assert.equal(word.getAttribute('aria-hidden'), 'true')
    assert.equal(word.textContent, '', 'not in the cell\'s text')
    assert.ok(word.classList.contains('block') && word.classList.contains('before:content-[attr(data-op)]'), 'above the figure')
    assert.equal(td.textContent.match(/Sum/g).length, 1, `${name}: "Sum" is said once: ${td.textContent}`)
    // On a phone each total is a line of its own: its name, then its figure.
    assert.ok(td.classList.contains('max-sm:flex') && td.classList.contains('max-sm:justify-between'))
  }
  assert.equal(cell('total').textContent, 'Sum of total: €303,264.60')
  assert.equal(cell('quantity').textContent, 'Sum of quantity: 6,117')
  // A phone's footer is as tall as its lines: a fixed height would squeeze them out of sight.
  assert.ok(app.$('main tfoot tr').classList.contains('max-sm:h-auto'))
})

test('the count asks for summaries only while a listed column declares one', async () => {
  const app = await mount('/resources/articles', orders({ summary: null }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  await waitFor(() => counts(app).length > 0)
  assert.ok(counts(app).every((path) => !path.includes('with=summaries')), counts(app).join(' | '))
  assert.ok(app.$('main tfoot') === null)
})

test('a grouped list remembers its header rows in its skeleton', async () => {
  const app = await mount('/resources/articles?group_by=status', orders(), (method, path) => (isList(path) ? listOf({ groups: statusGroups() }) : incidental(method, path)))
  const known = app.dom.window.__backroomCache.knownRowCount(['list', 'articles', lists(app)[0].slice('/resources/articles'.length)])
  assert.equal(known, 5, 'three rows and two headers')
})

test('a relation tab marks its toned rows too', async () => {
  const schema = orders()
  schema.resources.push(resourceEntry({
    slug: 'lines', label: 'Line', plural_label: 'Lines', title_field: 'name',
    fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('name', { type: 'string' }, { show_in_list: true }), field('order_id', { type: ['integer', 'null'] }, { show_in_list: true, kind: 'relation', filterable: true, relation: { target_resource: 'articles', display_field: 'title' } })],
  }))
  schema.resources[0].related = [relatedList({ key: 'related.lines.order_id', tab: 'lines', kind: 'has_many', resource: 'lines', field: 'order_id', label: 'Lines', columns: null })]
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (path.startsWith('/resources/lines')) return { body: listBody([{ id: 4, name: 'Late line', order_id: 1 }], { has_more: false, has_more_exact: true, total_exact: true, labels: {}, tones: { 4: { tone: 'critical', label: 'Late' } } }) }
    return incidental(method, path)
  })
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Lines'))
  await waitFor(() => app.$('tr[data-tone]') !== null)
  const row = app.$('tr[data-tone]')
  assert.equal(row.dataset.tone, 'critical')
  assert.match(row.textContent, /Late: Late line/)
})

test('a list read that brings new tones and groups keeps the focused switch', async () => {
  const schema = orders()
  schema.resources[0].fields.push(field('paid', { type: ['boolean', 'null'] }, { show_in_list: true, editable_on_index: true, writable_on_update: true }))
  let listed = 0
  const paidRows = () => rows().map((each) => ({ ...each, paid: false, title: listed > 1 ? `${each.title} again` : each.title }))
  const app = await mount('/resources/articles?group_by=status', schema, (method, path) => {
    if (!isList(path)) return incidental(method, path)
    listed++
    const extra = listed > 1 ? { tones: { 1: { tone: 'warning', label: 'Overdue' } }, groups: statusGroups() } : {}
    return { body: listBody(paidRows(), { has_more: false, has_more_exact: true, total_exact: true, labels: {}, versions: { 1: 'v1', 2: 'v1', 3: 'v1' }, ...extra }) }
  })
  const featured = () => app.$('main tbody[data-swap] [data-inline-edit=paid]')
  const before = featured()
  assert.ok(before !== null, 'an inline switch')
  before.focus()
  app.dom.window.__backroomCache.afterWrite('articles')
  await waitFor(() => /Anvil again/.test(app.$('main tbody[data-swap]').textContent))
  assert.equal(headers(app).length, 2, 'the new groups')
  assert.ok(app.$('main tbody[data-swap] tr[data-tone=warning]') !== null, 'the new tone')
  assert.ok(featured() === before, 'the same switch')
  assert.ok(app.dom.window.document.activeElement === before, 'still focused')
})

// Rows have checkboxes only where the bulk bar has an action for them; the handle and checkbox
// columns line up between the header and the rows.
const checkboxes = (app) => app.$$('main table input[type=checkbox]')
/** The table's columns as each part of it counts them: the colgroup, the header, a row, a group header and the totals. */
function spans(app) {
  const width = (row) => [...row.children].filter((cell) => !cell.classList.contains('sm:hidden')).reduce((sum, cell) => sum + Number(cell.getAttribute('colspan') ?? 1), 0)
  const row = bodyRows(app).find((tr) => tr.dataset.group === undefined)
  return {
    cols: app.$$('main table colgroup col').length,
    head: width(app.$('main thead tr')),
    row: width(row),
    group: headers(app).length ? width(headers(app)[0]) : null,
    totals: app.$('main tfoot tr') ? width(app.$('main tfoot tr')) : null,
  }
}

test('a list with no bulk action shows no checkboxes, and its groups and totals span the columns it has', async () => {
  const app = await mount('/resources/articles?group_by=status', orders({ actions: [] }), (method, path) => {
    if (isCount(path)) return { body: { total: 3, exact: true, summaries: { total: { op: 'sum', value: '13.75' } } } }
    return isList(path) ? listOf({ groups: statusGroups() }) : incidental(method, path)
  })
  await waitFor(() => app.$('main tfoot [data-summary=total]') !== null)
  assert.equal(checkboxes(app).length, 0, 'no select-all box and no row boxes')
  assert.ok(app.$('main colgroup col[data-col=select]') === null, 'and no column kept for them')
  // The four listed fields and the row menu, in every part of the table.
  assert.deepEqual(spans(app), { cols: 5, head: 5, row: 5, group: 5, totals: 5 })
  // The first field starts at the card's inset, as the checkbox would have.
  assert.ok(app.$('main thead th').classList.contains('pl-4'), app.$('main thead th').className)
  assert.ok(bodyRows(app)[1].querySelector('td').classList.contains('pl-4'))
})

test('a list whose first column is totalled with nothing before it keeps the totals heading off the table', async () => {
  const schema = manifest({ fields: [field('stock', { type: 'integer' }, { show_in_list: true, kind: 'integer', summary: 'sum' }), field('title', { type: 'string' }, { show_in_list: true })] })
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (isCount(path)) return { body: { total: 1, exact: true, summaries: { stock: { op: 'sum', value: 4 } } } }
    return isList(path) ? { body: listBody([{ id: 1, stock: 4, title: 'A' }], { has_more: false, has_more_exact: true, total_exact: true }) } : incidental(method, path)
  })
  await waitFor(() => /4/.test(app.$('main tfoot [data-summary=stock]')?.textContent ?? ''))
  const heading = app.$('main tfoot th[scope=row]')
  assert.ok(heading.classList.contains('sm:hidden'), `a phone's line only: ${heading.className}`)
  assert.equal(heading.getAttribute('colspan'), '1')
  assert.deepEqual(spans(app), { cols: 3, head: 3, row: 3, group: null, totals: 3 })
})

test('a list with a bulk action keeps its checkboxes, and selecting a row opens the bulk bar', async () => {
  const app = await mount('/resources/articles?group_by=status', orders(), (method, path) => (isList(path) ? listOf({ groups: statusGroups() }) : incidental(method, path)))
  assert.ok(app.$('main thead input[type=checkbox]') !== null, 'the select-all box')
  assert.equal(bodyRows(app).filter((tr) => tr.querySelector('input[type=checkbox]')).length, 3, 'a box on every row')
  // The checkbox column, the four listed fields and the row menu.
  assert.deepEqual(spans(app), { cols: 6, head: 6, row: 6, group: 6, totals: 6 })
  await app.click(bodyRows(app)[1].querySelector('input[type=checkbox]'))
  assert.match(app.$('[data-bulk]')?.textContent ?? '', /Publish/, 'the bulk bar offers the action')
})

test('switching between a list with bulk actions and a trash without them drops the boxes and the selection', async () => {
  const schema = orders({ home: '' })
  const resource = schema.resources[0]
  resource.abilities = { ...resource.abilities, create: true, update: true, delete: true, soft_delete: true }
  // The trash's built-ins, offered on a row only: the Deleted view has no bulk action.
  resource.actions = [...resource.actions, ...['@restore', '@force_delete'].map((name) => actionEntry({ name, label: name, builtin: true, placement: ['row', 'detail'] }))]
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? listOf(path.includes('trashed=only') ? { trashed: [1, 2, 3] } : {}) : incidental(method, path)))
  await app.click(bodyRows(app)[0].querySelector('input[type=checkbox]'))
  assert.ok(app.$('[data-bulk]') !== null, 'live: a selection opens the bulk bar')
  await visit(app, '/resources/articles?trashed=only')
  await waitFor(() => checkboxes(app).length === 0)
  assert.ok(app.$('[data-bulk]') === null, 'Deleted: no boxes and no bulk bar')
  assert.equal(spans(app).row, spans(app).head)
  await visit(app, '/resources/articles')
  await waitFor(() => checkboxes(app).length > 0)
  assert.ok(checkboxes(app).every((box) => !box.checked), 'back live: the boxes again, none checked')
  assert.ok(app.$('[data-bulk]') === null)
})

test('the handle and checkbox columns pad their header as their cells, with or without each other', async () => {
  const padding = (cell) => cell.className.split(' ').filter((name) => /^p[xlr]-/.test(name)).sort().join(' ')
  for (const handles of [false, true]) {
    for (const selectable of [false, true]) {
      const label = `handles ${handles}, checkboxes ${selectable}`
      const schema = manifest({
        fields: [
          field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
          field('title', { type: 'string' }, { show_in_list: true, sortable: true }),
          field('position', { type: 'integer' }, { show_in_list: true, sortable: true }),
        ],
      })
      Object.assign(schema.resources[0], { title_field: 'title', default_sort: 'position', actions: selectable ? [actionEntry()] : [], ...(handles ? { reorder: { column: 'position', within: null } } : {}) })
      const data = [{ id: 1, title: 'Alpha', position: 1 }, { id: 2, title: 'Beta', position: 2 }]
      const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? { body: listBody(data, { has_more: false, has_more_exact: true, total_exact: true }) } : incidental(method, path)))
      const ths = app.$$('main thead th')
      const tds = [...bodyRows(app)[0].children]
      const cols = app.$$('main table colgroup col')
      assert.equal(ths.length, tds.length, label)
      assert.equal(cols.length, ths.length, label)
      assert.ok(ths.every((th) => !th.classList.contains('w-10') && !/\bfirst:/.test(th.className)), `${label}: no first-column width or padding rule`)
      const utility = (handles ? ['reorder'] : []).concat(selectable ? ['select'] : [])
      assert.deepEqual(cols.slice(0, utility.length).map((col) => col.dataset.col), utility, label)
      for (const [index, id] of utility.entries()) {
        assert.equal(padding(ths[index]), padding(tds[index]), `${label}: the ${id} header pads as its cells`)
        assert.equal(cols[index].style.width, id === 'select' ? '2.5rem' : '2.25rem', `${label}: the ${id} column's width`)
      }
      if (selectable) {
        const at = utility.indexOf('select')
        assert.ok(ths[at].querySelector('input[type=checkbox]') !== null && tds[at].querySelector('input[type=checkbox]') !== null, `${label}: the select-all box above the row boxes`)
        assert.equal(padding(ths[at]), 'pl-4 pr-0', label)
      }
      // The first field: at the card's inset with nothing before it, else as every other field.
      const first = utility.length
      assert.equal(ths[first].classList.contains('pl-4'), utility.length === 0, `${label}: the first field's header`)
      assert.equal(tds[first].classList.contains('pl-4'), utility.length === 0, `${label}: the first field's cells`)
    }
  }
})

test('dropping bulk actions on a manifest refresh or clearing selection also clears All matching', async () => {
  const bulk = actionEntry({ name: 'archive', label: 'Archive', side_effect: 'mutating', target: 'records', placement: ['bulk'], max_targets: 1000 })
  const withBulk = orders({ home: '', actions: [bulk] })
  const withoutBulk = orders({ home: '', actions: [] })
  let current = { schema: withBulk, etag: '"v1"' }
  const app = await mount(
    '/resources/articles',
    () => ({ __reply: { status: 200, body: current.schema, headers: { etag: current.etag } } }),
    (method, path) => (isList(path) ? listOf() : incidental(method, path)),
  )
  const reload = async (schema, etag) => {
    const before = app.calls.filter((call) => call.path === '/schema').length
    current = { schema, etag }
    app.dom.window.__backroomCache.revoke('item:nothing')
    await waitFor(() => app.calls.filter((call) => call.path === '/schema').length > before)
    await sleep(80)
  }

  // Select all matching, then lose bulk actions and regain them on the same query.
  app.$('input[aria-label="Select all"]').click()
  await waitFor(() => app.$('[data-bulk]') !== null)
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  await reload(withoutBulk, '"v2"')
  await waitFor(() => checkboxes(app).length === 0)
  await reload(withBulk, '"v3"')
  await waitFor(() => checkboxes(app).length > 0)
  app.$('input[aria-label="Select all"]').click()
  await waitFor(() => app.$('[data-bulk]') !== null)
  assert.doesNotMatch(app.$('[data-bulk]').textContent, /All matching/, 'manifest refresh dropped All matching')

  // Select all matching again, clear via the button, then reselect the page.
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Clear selection'))
  assert.ok(app.$('[data-bulk]') === null)
  app.$('input[aria-label="Select all"]').click()
  await waitFor(() => app.$('[data-bulk]') !== null)
  assert.doesNotMatch(app.$('[data-bulk]').textContent, /All matching/, 'Clear button also dropped All matching')

  // Unchecking and rechecking the header checkbox drops All matching.
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  app.$('input[aria-label="Select all"]').click()
  await waitFor(() => app.$('[data-bulk]') === null)
  app.$('input[aria-label="Select all"]').click()
  await waitFor(() => app.$('[data-bulk]') !== null)
  assert.doesNotMatch(app.$('[data-bulk]').textContent, /All matching/, 'toggling Select all off and on drops All matching')

  // Unchecking and rechecking a single row checkbox also drops All matching.
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  const firstRowBox = bodyRows(app)[0].querySelector('input[type=checkbox]')
  firstRowBox.click()
  await waitFor(() => !/All matching/.test(app.$('[data-bulk]').textContent))
  firstRowBox.click()
  await sleep(60)
  assert.doesNotMatch(app.$('[data-bulk]').textContent, /All matching/, 'deselecting and reselecting one row drops All matching')
})

test('resource fields named select or __backroom_actions never collide with utility columns', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true }),
      field('select', { type: 'string' }, { show_in_list: true }),
      field('__backroom_actions', { type: 'string' }, { show_in_list: true }),
    ],
  })
  Object.assign(schema.resources[0], { title_field: 'title', actions: [] })
  const data = [{ id: 1, title: 'Alpha', select: 'pick-a', __backroom_actions: 'act-a' }, { id: 2, title: 'Beta', select: 'pick-b', __backroom_actions: 'act-b' }]
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? { body: listBody(data, { has_more: false, has_more_exact: true, total_exact: true }) } : incidental(method, path)))
  assert.equal(checkboxes(app).length, 0)
  const ths = app.$$('main thead th')
  const selectHeader = ths.find((th) => /Select/i.test(th.textContent))
  assert.ok(selectHeader !== undefined, 'the select field has its own header')
  assert.ok(!selectHeader.classList.contains('cursor-pointer'), 'not styled as the checkbox header')
  const row = bodyRows(app)[0]
  const selectCell = [...row.children].find((td) => td.textContent.includes('pick-a'))
  assert.ok(selectCell !== undefined, 'the select field renders its value')
  assert.ok(!selectCell.classList.contains('cursor-pointer'), 'not styled as a checkbox cell')
  const actionsFieldCell = [...row.children].find((td) => td.textContent.includes('act-a'))
  assert.ok(actionsFieldCell !== undefined, 'a field matching the utility prefix still renders its own value')
  await app.click(selectHeader)
  await app.click(selectCell)
  assert.ok(app.$('[data-bulk]') === null, 'clicking the select field opens no bulk bar')
})

test('mobile card secondary fields indent for checkboxes only when checkboxes exist', async () => {
  const secondary = (app) => [...bodyRows(app)[0].children].filter((td) => td.classList.contains('max-sm:block'))
  const withBoxes = await mount('/resources/articles', orders({ home: '' }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  assert.ok(secondary(withBoxes).length > 0)
  assert.ok(secondary(withBoxes).every((td) => td.classList.contains('max-sm:pl-6')), 'indented when checkboxes are shown')
  const withoutBoxes = await mount('/resources/articles', orders({ home: '', actions: [] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  assert.ok(secondary(withoutBoxes).length > 0)
  assert.ok(secondary(withoutBoxes).every((td) => !td.classList.contains('max-sm:pl-6')), 'flush when checkboxes are omitted')
})
