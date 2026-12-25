// SPA tests: list polish (the Deleted toggle, in-cell enum edits, the filter bar, row
// button slots and looks, the row menu and the pinned actions column).
import assert from 'node:assert/strict'
import { countOf, incidental, mount, sleep, test } from './harness.mjs'
import { actionEntry, field, m10Manifest, m12Manifest, m17LinkSchema, m8Manifest, m17Orders, m17Shop, manifest, rows3, roundThreeFields, roundThreeRow, waitFor, withTrash } from './fixtures.mjs'

const listReply = (data, extra = {}) => ({ body: { data, page: 1, per_page: 25, total: data.length, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...extra } })
const shellRead = (method, path) => method === 'GET' && !path.startsWith('/resources/articles')
const counted = (path) => (path.startsWith('/resources/articles/count') ? { body: { total: 3, exact: true } } : null)

test('list polish: a resource whose only built-ins are relation ones offers no Deleted toggle', async () => {
  const schema = m10Manifest()
  schema.resources[0].actions = [
    ...schema.resources[0].actions,
    actionEntry({ name: '@detach.tags', label: 'Detach', description: '', side_effect: 'mutating', target: 'records', placement: ['row'], builtin: true, input_schema: { type: 'object', properties: {} } }),
  ]
  const app = await mount('/resources/articles', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : counted(path) ?? listReply(rows3())))
  assert.ok(!app.$('[data-toolbar] [role=tablist][aria-label=Records]'), 'no All / Deleted toggle')
})

test('list polish: a refused switch to Deleted shows its error instead of updating forever', async () => {
  let refused = 0
  const app = await mount('/resources/articles', withTrash(m10Manifest()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (counted(path)) return counted(path)
    if (/[?&]trashed=only/.test(path)) {
      refused++
      return { status: 422, body: { error: { code: 'validation', message: "This resource doesn't keep deleted records." } } }
    }
    return listReply(rows3())
  })
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Deleted'))
  // Bounded: a list that asks again and again would never settle.
  for (let waited = 0; waited < 600 && refused < 20; waited += 50) await sleep(50)
  assert.ok(refused <= 3, `the refused list is asked a bounded number of times (${refused})`)
  const text = app.dom.window.document.body.textContent
  assert.match(text, /doesn't keep deleted records/, 'the error shows')
  assert.doesNotMatch(text, /Updating/, 'the footer no longer says it is updating')
})

/** Tasks with a priority: an integer with three named choices, edited in its list cell. */
function prioritized() {
  const schema = m10Manifest()
  const resource = schema.resources[0]
  resource.abilities = { ...resource.abilities, update: true }
  resource.fields = [
    ...resource.fields,
    field('priority', { type: 'integer', oneOf: [{ const: 0, title: 'Low' }, { const: 1, title: 'Normal' }, { const: 2, title: 'Urgent' }] }, { show_in_list: true, editable_on_index: true, writable_on_update: true }),
  ]
  return schema
}
const prioritizedRows = () => rows3().map((row, index) => ({ ...row, priority: index % 3 }))
const versionsOf = (data) => Object.fromEntries(data.map((row) => [row.id, 'v1']))
const mountPrioritized = () => {
  const data = prioritizedRows()
  return mount('/resources/articles', prioritized(), (method, path) => (shellRead(method, path) ? incidental(method, path) : counted(path) ?? listReply(data, { versions: versionsOf(data) })))
}

test('list polish: an integer with named choices is as wide as its longest name and the menu arrow', async () => {
  const app = await mountPrioritized()
  const headers = app.$$('thead th').map((th) => th.textContent.trim())
  const index = headers.findIndex((text) => /^priority/i.test(text))
  assert.ok(index > 0, `a Priority column (${headers})`)
  const width = parseFloat(app.$$('colgroup col')[index].style.width)
  assert.ok(width >= 6.5, `"Urgent", its badge and the arrow fit (${width}rem)`)
})

test('list polish: an in-cell choice looks like a control and keeps its arrow beside a long value', async () => {
  const app = await mountPrioritized()
  const trigger = app.$('button[data-inline-edit=priority]')
  assert.ok(trigger, 'the cell is a button')
  assert.match(trigger.className, /(^| )border( |$)/, 'it has a control border')
  assert.match(trigger.className, /cursor-pointer/, 'it shows a pointer')
  const value = trigger.querySelector('[data-inline-value]')
  assert.ok(value && /min-w-0/.test(value.className) && /truncate/.test(value.className), 'the value gives way before the arrow does')
  const arrow = trigger.querySelector('svg')
  assert.ok(arrow && /shrink-0/.test(arrow.getAttribute('class')), 'the arrow never shrinks')
})

test('list polish: an in-cell choice is one control (its dot, its whole name and the arrow), never a badge boxed inside it', async () => {
  const app = await mountPrioritized()
  const triggers = app.$$('button[data-inline-edit=priority]')
  assert.equal(triggers.length, 3, 'one control per row')
  assert.deepEqual(triggers.map((trigger) => trigger.querySelector('[data-inline-value]').textContent), ['Low', 'Normal', 'Urgent'], 'each names its whole choice')
  for (const trigger of triggers) {
    const boxed = [...trigger.querySelectorAll('*')].filter((inner) => /(^| )(border|ring-1|ring-inset)( |$)/.test(inner.getAttribute('class') ?? ''))
    assert.equal(boxed.length, 0, `nothing inside draws a second box (${boxed.map((inner) => inner.getAttribute('class'))})`)
    const dot = trigger.querySelector('.rounded-full')
    assert.ok(dot && /size-1\.5/.test(dot.className) && /shrink-0/.test(dot.className), 'a small tone dot that never shrinks')
    assert.ok(dot.compareDocumentPosition(trigger.querySelector('[data-inline-value]')) & 4, 'the dot comes before the name')
    assert.match(trigger.className, /whitespace-nowrap/, 'the name stays on one line')
    const shown = trigger.querySelector('[data-inline-value]').textContent
    assert.ok(trigger.getAttribute('aria-label').startsWith(`${shown}, priority: `), `its name starts with what it shows (${trigger.getAttribute('aria-label')})`)
    // A negative margin would make the menu's wrapper narrower than the control, and the control's
    // `max-w-full` would then cut the name short.
    assert.doesNotMatch(trigger.className, /(^| )-m[xlr]-/, 'no negative margin')
    assert.doesNotMatch(trigger.closest('td').className, /text-right/, 'a named number lines up as words, not figures')
  }
  const header = app.$$('thead th').find((th) => /^priority/i.test(th.textContent.trim()))
  assert.doesNotMatch(header.className, /text-right/, 'and so does its header')
})

test('list polish: a record link button draws a link, and one that leaves the panel an arrow out', async () => {
  const schema = m17LinkSchema()
  Object.assign(schema.resources[0], { row_buttons: [['shop'], ['orders']], row_button_look: 'icon_and_text' })
  const data = [{ id: 1, title: 'A' }]
  const app = await mount('/resources/articles', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : counted(path) ?? listReply(data, { links: { 1: { '@shop': m17Shop, '@orders': m17Orders } } }))
  const drawn = (item) => app.$(`[data-row-button=${item}] svg`)?.innerHTML ?? null
  assert.ok(drawn('shop') && drawn('orders'), 'both draw an icon')
  assert.notEqual(drawn('shop'), drawn('orders'), 'the external one differs')
})

test('list polish: a refused sort stops showing its header busy', async () => {
  let refused = 0
  const app = await mount('/resources/articles', m8Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (counted(path)) return counted(path)
    if (/[?&]sort=/.test(path)) {
      refused++
      return { status: 422, body: { error: { code: 'validation', message: "This column can't be sorted." } } }
    }
    return listReply(rows3())
  })
  const header = app.$('button[aria-label="Sort by title"]')
  assert.ok(header, 'a sortable header')
  await app.click(header)
  for (let waited = 0; waited < 600 && refused === 0; waited += 50) await sleep(50)
  await sleep(100)
  assert.ok(refused > 0, 'the sorted list was asked')
  assert.match(app.dom.window.document.body.textContent, /can't be sorted/, 'the error shows')
  assert.ok(!app.$('thead button[data-busy]'), 'no header stays busy')
})

/** Articles with two counted views, a searchable title, a filterable status and a sortable title. */
function viewed() {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true, filterable: true, searchable: true, sortable: true }),
      field('status', { type: ['string', 'null'], enum: ['draft', 'published', null] }, { show_in_list: true, filterable: true, kind: 'enum' }),
    ],
  })
  schema.resources[0].views = [
    { name: 'drafts', label: 'Drafts', help: null, badge: null, count: true },
    { name: 'live', label: 'Live', help: null, badge: null, count: true },
  ]
  return schema
}

test('list polish: the view tabs count under the chips and the search, and only a chip or search change asks again', async () => {
  const asked = []
  const app = await mount('/resources/articles?q=mug&filter[status][in]=draft', viewed(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/views')) {
      const query = decodeURIComponent(path.slice('/resources/articles/views'.length))
      asked.push(query)
      // Under the status chip nothing is live; without it, five rows are.
      const chip = query.includes('filter[status]')
      return { body: { data: [{ name: 'drafts', count: chip ? 2 : 7, exact: true }, { name: 'live', count: chip ? 0 : 5, exact: true }] } }
    }
    if (path.startsWith('/resources/articles/count')) return countOf(2)
    return listReply(rows3())
  })
  const tab = (label) => app.$$('[role=tab]').find((candidate) => candidate.textContent.startsWith(label))
  await waitFor(() => asked.length > 0 && /0/.test(tab('Live').textContent))
  assert.deepEqual(asked, ['?q=mug&filter[status][in]=draft'], 'the tab counts ask with the list\'s search and chips')
  assert.equal(tab('Live').textContent, 'Live0', 'a tab with no matching rows says so')
  assert.match(tab('Live').querySelector('[data-count]').className, /min-w-\[calc\(3ch\+0\.75rem\)\]/, 'its pill holds three digits, so a count that changes with a chip never moves the tabs after it')

  // A tab, a sort or a page asks nothing new: none of them changes a tab's count.
  await app.click(tab('Live'))
  await sleep(150)
  await app.click(app.$('button[aria-label="Sort by title"]'))
  await sleep(150)
  assert.match(decodeURIComponent(app.dom.window.location.search), /view=live/)
  assert.match(decodeURIComponent(app.dom.window.location.search), /sort=/)
  assert.deepEqual(asked, ['?q=mug&filter[status][in]=draft'], `no new count for a tab or a sort (${asked})`)

  // Removing the chip counts again, under the search alone.
  await app.click(app.$('button[aria-label="Remove filter status"]'))
  await waitFor(() => asked.length > 1 && tab('Live').textContent === 'Live5')
  assert.equal(asked.at(-1), '?q=mug', 'the search still narrows the counts')
})

test('a view tab that doesn\'t fit whole, its count included, goes in More rather than half under the fade', async () => {
  const schema = viewed()
  const names = ['unpaid', 'to_ship', 'refunded', 'today']
  schema.resources[0].views = names.map((name) => ({ name, label: name, help: null, badge: null, count: true }))
  // Every tab is 90 px wide and More 60 px; the bar holds 320 px.
  const lay = (window) => {
    const proto = window.HTMLElement.prototype
    Object.defineProperty(proto, 'clientWidth', { configurable: true, get() { return this.firstElementChild?.getAttribute?.('role') === 'tablist' ? 320 : 0 } })
    Object.defineProperty(proto, 'offsetWidth', { configurable: true, get() { return this.getAttribute?.('role') === 'tab' ? 90 : this.hasAttribute?.('data-more-views') ? 60 : 0 } })
  }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/views')) return { body: { data: names.map((name) => ({ name, count: 172, exact: true })) } }
    return counted(path) ?? listReply(rows3())
  }, { before: lay })
  const tabs = () => app.$$('[role=tab]').map((tab) => tab.dataset.view)
  // All, one view and More: 90 + 90 + 60 = 240 fit 320; a second view (330) would be cut.
  assert.deepEqual(tabs(), ['', 'unpaid'], 'only whole tabs')
  assert.ok(app.$('[data-more-views]'), 'the rest are in More')
  await app.click(app.$('[data-more-views] button'))
  assert.deepEqual(app.$$('[role=menuitem]').map((item) => item.textContent.trim()), ['to_ship', 'refunded', 'today'])

  const { fitTabs } = app.dom.window.__backroomPresentation
  const widths = new Map([[null, 40], ['a', 90], ['b', 90], ['c', 90]])
  assert.equal(fitTabs(['a', 'b', 'c'], widths, 400, 60, 4, null), 3, 'everything fits: no More')
  assert.equal(fitTabs(['a', 'b', 'c'], widths, 300, 60, 4, null), 2, 'More takes the third')
  assert.equal(fitTabs(['a', 'b', 'c'], widths, 300, 60, 4, 'c'), 1, 'the active tab keeps its place: one fewer beside it')
  assert.equal(fitTabs(['a', 'b', 'c'], widths, 0, 60, 4, null), 3, 'unmeasured: as declared')
})

test('the Columns menu says which ticked columns this width sets aside, until a column is chosen', async () => {
  const narrow = (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 480 })
  const app = await mount('/resources/articles', m12Manifest({}, roundThreeFields()), () => listReply([roundThreeRow]), { before: narrow })
  const headers = app.$$('thead th').map((th) => th.textContent.trim())
  assert.ok(!headers.includes('domain'), `domain steps aside: ${headers}`)
  await app.click(app.$('button[aria-label="Columns"]'))
  const row = (name) => app.$$('[data-columns-menu] label').find((label) => label.querySelector('span')?.firstElementChild?.textContent === name)
  for (const name of ['domain', 'product']) {
    const cue = row(name)?.querySelector('[data-narrowed]')
    assert.ok(cue, `${name} is ticked and set aside`)
    assert.equal(cue.textContent, 'Hidden at this width')
    assert.equal(row(name).querySelector('input').getAttribute('aria-describedby'), cue.id, 'read with its checkbox')
  }
  assert.ok(row('total').querySelector('[data-narrowed]') === null, 'a column in sight has no cue')
  // Once the viewer chooses columns, every ticked one shows (scrolling sideways if it must).
  await app.click(row('quantity').querySelector('input'))
  assert.ok(app.$('[data-columns-menu] [data-narrowed]') === null)
})

test('a raw JSON column drawn by an element ranks as a value, not a flag, when the list makes room', async () => {
  const narrow = (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 480 })
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: false }),
    field('title', { type: 'string' }, { show_in_list: true }),
    // Every JSON type, booleans among them: before the fix this ranked (and sized) as a tick.
    field('shipment', { type: ['object', 'array', 'string', 'number', 'boolean', 'null'] }, { show_in_list: true, kind: 'raw_json', raw_json: true, computed: true, read_only: true, writable: false, display_element: { tag: 'demo-unregistered', min_width: 5.5, grow: 0.1 } }),
    field('domain', { type: 'string' }, { show_in_list: true, computed: true, read_only: true, writable: false }),
  ]
  // A bulk action: its checkbox column takes its share of the narrow card too.
  const app = await mount('/resources/articles', m12Manifest({ actions: [actionEntry()] }, fields), () => listReply([{ id: 1, title: 'A-1', shipment: { stage: 'placed' }, domain: 'example.net' }]), { before: narrow })
  const headers = app.$$('thead th').map((th) => th.textContent.trim())
  // Equal rank, so the rightmost steps aside: the domain, listed after the shipment.
  assert.ok(headers.includes('shipment'), `the shipment stays: ${headers}`)
  assert.ok(!headers.includes('domain'), `the domain steps aside: ${headers}`)
})

test('a seven-column desktop list keeps its email column when every column fits with room to spare', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: false }),
    field('name', { type: 'string', title: 'Name' }, { show_in_list: true }),
    field('email', { type: 'string', title: 'Email' }, { show_in_list: true, display: { type: 'email' } }),
    field('department_id', { type: ['integer', 'null'], title: 'Department' }, { show_in_list: true, relation: { target_resource: 'departments', display_field: 'name' } }),
    field('job_title', { type: 'string', title: 'Job title' }, { show_in_list: true }),
    field('employment_type', { type: 'string', title: 'Employment type', enum: ['full_time', 'part_time', 'contractor', 'intern'], oneOf: [{ const: 'full_time', title: 'Full time' }, { const: 'part_time', title: 'Part time' }, { const: 'contractor', title: 'Contractor' }, { const: 'intern', title: 'Intern' }] }, { show_in_list: true, kind: 'enum' }),
    field('hire_date', { type: 'string', format: 'date', title: 'Hire date' }, { show_in_list: true, kind: 'date' }),
    field('is_active', { type: 'boolean', title: 'Active', oneOf: [{ const: true, title: 'Active' }, { const: false, title: 'Inactive' }] }, { show_in_list: true, kind: 'bool' }),
  ]
  const row = { id: 1, name: 'Carlos Wagner', email: 'carlos@example.test', department_id: 2, job_title: 'Staff Engineer', employment_type: 'contractor', hire_date: '2025-01-10', is_active: true }
  const desktop = (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 1136 })
  const schema = m12Manifest({ title_field: 'name' }, fields)
  const app = await mount('/resources/articles', schema, () => listReply([row], { labels: { department_id: { 2: 'Backend' } } }), { before: desktop })
  const headers = app.$$('thead th').map((th) => th.textContent.trim()).filter(Boolean)
  assert.ok(headers.includes('Email'), `email stays at 1440px desktop width: ${headers}`)
  assert.equal(headers.length, 8, `all seven columns plus actions: ${headers}`)
})

test('list rows keep scroll clearance above the sticky footer, toolbar controls share h-8, and mobile pagers fit inside narrow cards', async () => {
  const rows = Array.from({ length: 12 }, (_, index) => ({ ...roundThreeRow, id: index + 1, title: `A-${1001 + index}` }))
  const fields = roundThreeFields().map((f) => (f['x-admin']?.name === 'status' ? { ...f, 'x-admin': { ...f['x-admin'], filterable: true } } : f))
  const app = await mount('/resources/articles', m12Manifest({}, fields), () => listReply(rows, { total: 620, per_page: 10 }))
  const tr = app.$('tbody tr')
  assert.ok(tr.classList.contains('scroll-mb-16'), 'rows scroll clear of the sticky footer under keyboard focus')
  const footer = app.$('[data-list-footer]')
  const pager = footer.querySelector('[aria-label="Previous page"]').parentElement
  assert.ok(pager.classList.contains('max-sm:gap-0.5'), 'mobile pager tightens gaps so slots stay inside a 375px card')
  const columns = app.$('button[aria-label="Columns"]')
  assert.ok(columns.classList.contains('h-8'), 'Columns matches the h-8 toolbar controls beside it')
  const addFilter = app.$('[data-stop="add"]')
  assert.ok(addFilter.classList.contains('h-8'), '+ Filter matches the h-8 toolbar controls beside it')
  assert.ok(columns.closest('div.ml-auto') !== null, 'right-side toolbar utilities share one ml-auto cluster')
})

test('column tips meet the 24px target size and embedded compact lists show default sort icons and mobile card labels', async () => {
  const baseFields = roundThreeFields().map((f) => (f['x-admin']?.name === 'title' ? { ...f, 'x-admin': { ...f['x-admin'], sortable: true } } : f))
  const stockField = { ...baseFields[0], title: 'Stock', type: 'integer', 'x-admin': { ...baseFields[0]['x-admin'], name: 'stock', kind: 'integer', show_in_list: true, sortable: true, hints: { tooltip: 'Units on hand' } } }
  const fields = [...baseFields, stockField]
  const schema = m12Manifest({ default_sort: 'title' }, fields)
  const app = await mount('/resources/articles', schema, () => listReply([{ ...roundThreeRow, id: 1, title: 'A-1001', stock: 5 }]))
  const tip = app.$('thead [data-column-tip]')
  assert.ok(tip.classList.contains('size-6'), 'column tip button has a 24x24px hit area')
  const stockHeader = tip.closest('th')
  const stockSort = stockHeader.querySelector('button[aria-label="Sort by Stock"]')
  assert.ok(!stockSort.classList.contains('-mr-1.5'), 'numeric sort button omits -mr-1.5 when followed by a column tip')
  const row = app.$('tbody tr')
  assert.match(row.className, /scroll-mb-16/, 'row keeps scroll clearance above the sticky footer')
  assert.match(row.className, /\[&_:is\(a,button,input,select\)\]:scroll-mb-16/, 'focused row controls clear the sticky footer')

  const relatedSchema = {
    ...schema,
    dashboard: {
      columns: 4,
      flow: 'dense',
      poll: null,
      filters: [],
      items: [],
      resource_lists: [{ id: 'recent', label: 'Recent articles', resource: 'articles', per_page: 5, search: true, query: '', columns: ['title', 'stock'] }],
    },
  }
  const dash = await mount('/', relatedSchema, (method, path) =>
    path.startsWith('/resources/articles') ? listReply([{ ...roundThreeRow, id: 1, title: 'A-1001', stock: 5 }]) : incidental(method, path))
  const card = dash.$('[data-resource-list="recent"]')
  assert.ok(card, 'dashboard resource list renders')
  const titleTh = card.querySelector('thead th')
  assert.equal(titleTh.getAttribute('aria-sort'), 'ascending', 'embedded list reflects resource default sort')
  assert.ok(titleTh.querySelector('button svg'), 'embedded sortable header renders a sort icon')
  const table = card.querySelector('table')
  assert.ok(table.parentElement.classList.contains('overflow-x-auto'), 'embedded table scrolls horizontally when wide')
  assert.ok(table.classList.contains('max-sm:block'), 'embedded table switches to stacked cards on phones')
  assert.ok(card.querySelector('thead').classList.contains('max-sm:sr-only'), 'embedded table header hides visually on phones')
  assert.ok(card.querySelector('tbody td[data-label="Stock"] [data-column-tip]'), 'mobile card exposes column tip beside stock')
})
