// SPA tests: layouts. The compatibility snapshots pin the markup of layouts that declare no row
// or group, recorded from the bundle before rows existed; `UPDATE_LAYOUT_COMPAT=1` rewrites them.
import assert from 'node:assert/strict'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { RECORD_ACTIONS, incidental, mount, record, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, cityLink, dialogForm, field, group, m17Choose, m17FileHints, m17PageApi, m17PageSchema, m17Section, m17Settings, m28bInline, m28bLinked, manifest, rejected, ruBootstrap, tabbed, written } from './fixtures.mjs'

const COMPAT = new URL('../fixtures/layout-compat/', import.meta.url)

/** `html` without what changes from run to run: React's generated ids. */
const normalize = (html) => html.replace(/«[^»]*»/g, 'ID').replace(/_r_[0-9a-z]+_/g, 'ID').replace(/:r[0-9a-z]+:/g, 'ID')

/** Compares `element`'s markup with the snapshot `name`, or writes it under `UPDATE_LAYOUT_COMPAT=1`. */
function snapshot(name, element) {
  assert.ok(element, `${name}: nothing to snapshot`)
  const html = `${normalize(element.outerHTML).replace(/></g, '>\n<')}\n`
  const file = new URL(`${name}.html`, COMPAT)
  if (process.env.UPDATE_LAYOUT_COMPAT === '1') {
    mkdirSync(COMPAT, { recursive: true })
    writeFileSync(file, html)
    return
  }
  assert.ok(existsSync(file), `${name}: no snapshot; record it with UPDATE_LAYOUT_COMPAT=1`)
  const expected = readFileSync(file, 'utf8')
  if (html === expected) return
  const ours = html.split('\n')
  const theirs = expected.split('\n')
  const line = ours.findIndex((text, index) => text !== theirs[index])
  assert.fail(`${name}: markup differs from the snapshot at line ${line + 1}:\n  now:  ${ours[line]}\n  was:  ${theirs[line]}`)
}

const reading = (data) => (method, path) =>
  method === 'GET' && path.startsWith('/resources/articles/records/1') ? { body: record(data) } : incidental(method, path)

/** The page's main region: the form, or the record page's body. */
const main = (app) => app.$('main')

/** Every surface of `schema`: create, edit and the record page, each snapshot as `<name>-<surface>`. */
async function surfaces(name, schema, data) {
  const created = await mount('/resources/articles/new', schema(), incidental)
  snapshot(`${name}-create`, main(created))
  const edited = await mount('/resources/articles/records/1/edit', schema(), reading(data))
  snapshot(`${name}-edit`, main(edited))
  const shown = await mount('/resources/articles/records/1', schema(), reading(data))
  snapshot(`${name}-detail`, main(shown))
}

const plain = () => manifest({ fields: [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }),
  field('body', { type: 'string' }, { span: 'full' }),
  field('rank', { type: 'integer' }),
] })

const shelf = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }),
    field('cost', { type: 'integer' }, { panel: 'Costs' }),
  ] })
  schema.resources[0].layout = {
    tabs: [{ key: 'general', label: 'General' }, { key: 'pricing', label: 'Pricing' }],
    panels: [{ name: 'Costs', tab: 'pricing', columns: 2, aside: false, collapsed: false, description: null }],
    wide: false,
  }
  return schema
}

/** A custom resource's field in a panel its layout doesn't declare. */
const implicit = () => manifest({ fields: [
  field('id', { type: 'integer' }, { writable: false }),
  field('name', { type: 'string' }),
  field('note', { type: 'string' }, { panel: 'Loose' }),
] })

/** Panels with every setting: three and four columns, collapsible, a description and spans. */
const settings = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { panel: 'Wide', span: 2 }),
    field('code', { type: 'string' }, { panel: 'Wide' }),
    field('summary', { type: 'string' }, { panel: 'Wide', span: 'full' }),
    field('a', { type: 'string' }, { panel: 'Four', span: 3 }),
    field('b', { type: 'string' }, { panel: 'Four' }),
    field('notes', { type: 'string' }, { panel: 'Later' }),
  ] })
  schema.resources[0].layout = {
    tabs: [],
    panels: [
      { name: 'Wide', tab: null, columns: 3, aside: false, collapsed: false, description: 'Three columns.' },
      { name: 'Four', tab: null, columns: 4, aside: false, collapsed: false, description: null },
      { name: 'Later', tab: null, columns: 1, aside: false, collapsed: false, collapsible: true, description: null },
    ],
    wide: true,
  }
  return schema
}

/** An aside whose fields span two columns. */
const asideSpan = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }),
    field('status', { type: 'string' }, { panel: 'Status', span: 2 }),
    field('owner', { type: 'string' }, { panel: 'Status' }),
  ] })
  schema.resources[0].layout = {
    tabs: [],
    panels: [{ name: 'Status', tab: null, columns: 3, aside: true, collapsed: false, description: null }],
    wide: true,
  }
  return schema
}

/** A second tab whose fields show only on edit and the record page. */
const emptyTabForm = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'main' }),
    field('audit_note', { type: 'string' }, { tab: 'later', hide_on_create: true }),
  ] })
  schema.resources[0].layout = { tabs: [{ key: 'main', label: 'Main' }, { key: 'later', label: 'Later' }], panels: [], wide: false }
  return schema
}

/** A second tab whose fields never show on the record page. */
const emptyTabRecord = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'main' }),
    field('draft_note', { type: 'string' }, { tab: 'drafts', hide_on_detail: true }),
  ] })
  schema.resources[0].layout = { tabs: [{ key: 'main', label: 'Main' }, { key: 'drafts', label: 'Drafts' }], panels: [], wide: false }
  return schema
}

test('layout compat: a resource without a layout keeps its markup', async () => {
  await surfaces('plain', plain, { id: 1, title: 'T', body: 'B', rank: 2 })
})

test('layout compat: tabs, panels, a collapsed panel and an aside keep their markup', async () => {
  await surfaces('tabbed', tabbed, { id: 1, name: 'Lamp', gift: false, gift_message: null, variants: [], cost: 1, active: true })
})

test('layout compat: a hand-built second-tab panel keeps its markup', async () => {
  await surfaces('shelf', shelf, { id: 1, name: 'Shelf', cost: 1 })
})

test('layout compat: an implicit panel keeps its markup', async () => {
  await surfaces('implicit', implicit, { id: 1, name: 'N', note: 'x' })
})

test('layout compat: panel settings and spans keep their markup', async () => {
  await surfaces('settings', settings, { id: 1, name: 'N', code: 'C', summary: 'S', a: 'A', b: 'B', notes: '' })
})

test('layout compat: spans in an aside (aside-span)', async () => {
  await surfaces('aside-span', asideSpan, { id: 1, name: 'N', status: 'open', owner: 'Ada' })
})

test('layout compat: spans in compact forms (dialog-span)', async () => {
  const wide = (schema) => {
    const cities = schema.resources.find((resource) => resource.slug === 'cities')
    cities.fields.push(field('region', { type: 'string' }, { span: 3 }), field('about', { type: 'string' }, { span: 'full' }))
    return schema
  }
  const app = await mount('/resources/articles/new', wide(m28bInline()), incidental)
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  snapshot('dialog-span-single', dialogForm(app))
  const fields = [field('shop_name', { type: 'string' }, { span: 3 }), field('note', { type: 'string' }), field('about', { type: 'string' }, { span: 'full' })]
  const page = await mount('/pages/ops', m17PageSchema([m17Section({ fields })]), m17PageApi())
  snapshot('dialog-span-section', page.$('[data-section=settings] form') ?? page.$('form'))
})

test('layout compat: a tab empty on create (empty-tab-form)', async () => {
  const app = await mount('/resources/articles/new', emptyTabForm(), incidental)
  snapshot('empty-tab-form-create', main(app))
})

test('layout compat: a tab empty on the record page (empty-tab-record)', async () => {
  const app = await mount('/resources/articles/records/1', emptyTabRecord(), reading({ id: 1, name: 'N', draft_note: 'x' }))
  snapshot('empty-tab-record-detail', main(app))
})

// ── Rows and groups ──────────────────────────────────────────────────────────────────────────────

const panel = (name, extra = {}) => ({ name, tab: 'main', columns: 2, aside: false, collapsed: false, description: null, ...extra })
const place = (key, stack, weight) => ({ row: { key, stack, weight } })
const priced = { op: 'eq', col: 'priced', val: true }

/**
 * Main: Basics, then a row: Pricing and the `restock` group (3 shares) beside Inventory (2), all but
 * Inventory shown while `priced`. More: a row of a collapsed panel, a group and a third stack shown
 * while `priced` (1:1:3).
 */
const rowed = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'main', panel: 'Basics' }),
    field('priced', { type: 'boolean' }, { tab: 'main', panel: 'Basics' }),
    field('price', { type: ['integer', 'null'] }, { tab: 'main', panel: 'Pricing', visible_when: priced }),
    field('cutoff', { type: ['string', 'null'] }, { tab: 'main', panel: 'restock', span: 2, visible_when: priced }),
    field('next_at', { type: ['string', 'null'] }, { tab: 'main', panel: 'restock', visible_when: priced }),
    field('stock', { type: 'integer' }, { tab: 'main', panel: 'Inventory' }),
    field('notes', { type: ['string', 'null'] }, { tab: 'main', panel: 'Inventory', span: 'full' }),
    field('extra', { type: ['string', 'null'] }, { tab: 'more', panel: 'Extra' }),
    field('bit', { type: ['string', 'null'] }, { tab: 'more', panel: 'bits' }),
    field('later', { type: ['string', 'null'] }, { tab: 'more', panel: 'Later', visible_when: priced }),
  ] })
  schema.resources[0].layout = {
    tabs: [{ key: 'main', label: 'Main' }, { key: 'more', label: 'More' }],
    panels: [
      panel('Basics'),
      panel('Pricing', place('row-1', 0, 3)),
      panel('restock', { group: true, ...place('row-1', 0, 3) }),
      panel('Inventory', { columns: 1, ...place('row-1', 1, 2) }),
      panel('Extra', { tab: 'more', collapsed: true, ...place('row-2', 0, 1) }),
      panel('bits', { tab: 'more', group: true, ...place('row-2', 1, 1) }),
      panel('Later', { tab: 'more', ...place('row-2', 2, 3) }),
    ],
    wide: true,
  }
  return schema
}
const rowedData = (extra = {}) => ({ id: 1, name: 'Lamp', priced: true, price: 10, cutoff: 'Fri', next_at: 'Mon', stock: 3, notes: '', extra: null, bit: null, later: null, ...extra })
const rowedApi = (data) => (method, path) =>
  method === 'GET' && path.startsWith('/resources/articles/records/1') ? { body: record(data) } : incidental(method, path)

const rowOf = (app, key) => app.$(`[data-row="${key}"]`)
const gridOf = (app, key) => rowOf(app, key)?.firstElementChild
const stacksOf = (app, key) => [...(gridOf(app, key)?.children ?? [])].map((stack) => stack.dataset.stack)
const cardOf = (element) => element?.closest('.rounded-lg.border')

test('arrange folds a row\'s cards by stack, keeps received indices and keys, and prunes what is gone', async () => {
  const app = await mount('/resources/articles/new', rowed(), incidental)
  const { arrange } = app.dom.window.__backroomPresentation
  const layout = rowed().resources[0].layout
  const hints = (item) => item
  const shape = (blocks) => JSON.parse(JSON.stringify(blocks)).map((block) => block.kind === 'card'
    ? [block.key, block.items.map((item) => item.name)]
    : [block.key, block.stacks.map((stack) => [stack.key, stack.weight, stack.cards.map((card) => card.key)])])
  const items = [
    { name: 'loose', tab: 'main' },
    { name: 'stock', panel: 'Inventory', tab: 'main' },
    { name: 'price', panel: 'Pricing', tab: 'main' },
    { name: 'odd', panel: 'Implicit', tab: 'main' },
    { name: 'cutoff', panel: 'restock', tab: 'main' },
    { name: 'name', panel: 'Basics', tab: 'main' },
    { name: 'extra', panel: 'Extra', tab: 'more' },
  ]
  assert.deepEqual(shape(arrange(items, hints, layout, 'main')), [
    ['panel:', ['loose']],
    ['panel:Basics', ['name']],
    ['row:row-1', [['stack:0', 3, ['panel:Pricing', 'panel:restock']], ['stack:1', 2, ['panel:Inventory']]]],
    ['panel:Implicit', ['odd']],
  ])
  // Stack 0 gone: the row stays, and stack 1 keeps its index and key.
  const without = items.filter((item) => !['price', 'cutoff'].includes(item.name))
  assert.deepEqual(shape(arrange(without, hints, layout, 'main')), [
    ['panel:', ['loose']],
    ['panel:Basics', ['name']],
    ['row:row-1', [['stack:1', 2, ['panel:Inventory']]]],
    ['panel:Implicit', ['odd']],
  ])
  // A row with nothing left is gone; the other tab's row is on its own tab.
  assert.deepEqual(shape(arrange(items.filter((item) => item.name === 'name'), hints, layout, 'main')), [['panel:Basics', ['name']]])
  assert.deepEqual(shape(arrange(items, hints, layout, 'more')), [['row:row-2', [['stack:0', 1, ['panel:Extra']]]]])
})

test('a row lays its stacks out by weight from its threshold, measures grids on the stack, and a group has no card', async () => {
  const app = await mount('/resources/articles/records/1/edit', rowed(), rowedApi(rowedData()))
  assert.ok(app.$('form').closest('.max-w-6xl'), 'the server says wide')
  assert.ok(rowOf(app, 'row-1').className.includes('@container'))
  const grid = gridOf(app, 'row-1')
  assert.equal(grid.className, 'grid items-start gap-4 @[36rem]:grid-cols-[var(--backroom-row)]')
  assert.equal(grid.style.getPropertyValue('--backroom-row'), 'minmax(0, 3fr) minmax(0, 2fr)')
  assert.deepEqual(stacksOf(app, 'row-1'), ['0', '1'])
  for (const stack of grid.children) assert.equal(stack.className, '@container min-w-0 space-y-4')
  // A panel's grid and its spans in a stack follow the stack's width, at the same threshold.
  assert.ok(group(app, 'price').parentElement.className.includes('@[24rem]:grid-cols-2'))
  assert.ok(!group(app, 'price').parentElement.className.includes('sm:grid-cols'))
  assert.ok(group(app, 'cutoff').className.includes('@[24rem]:col-span-2'))
  assert.ok(!group(app, 'cutoff').className.includes('sm:col-span'))
  assert.ok(group(app, 'notes').className.split(' ').includes('col-span-full'))
  assert.ok(!group(app, 'notes').className.includes('sm:col-span-full'))
  assert.ok(!/grid-cols/.test(group(app, 'stock').parentElement.className), 'one column: no column class')
  // Outside rows, nothing changes.
  assert.ok(group(app, 'name').parentElement.className.includes('sm:grid-cols-2'))
  // The group: its grid alone, no card or heading, under its stack.
  const restock = app.$('[data-group="restock"]')
  assert.ok(restock && group(app, 'cutoff').parentElement === restock)
  assert.ok(restock.className.includes('@[24rem]:grid-cols-2'))
  assert.ok(cardOf(restock) === null, 'no card')
  assert.ok(restock.parentElement.dataset.stack === '0')
  assert.ok(restock.querySelector('h2, summary') === null)
  assert.doesNotMatch(gridOf(app, 'row-1').textContent, /restock/, 'the key is never shown')
  // The other tab's row: three stacks declared, two left (1:1), so its threshold is 1:1's.
  const more = gridOf(app, 'row-2')
  assert.deepEqual(stacksOf(app, 'row-2'), ['0', '1', '2'])
  assert.ok(more.className.includes('@[72rem]:grid-cols-'))
  await app.click(group(app, 'priced').querySelector('input'))
  assert.deepEqual(stacksOf(app, 'row-2'), ['0', '1'])
  assert.ok(gridOf(app, 'row-2').className.includes('@[29rem]:grid-cols-'), 'from the stacks still drawn')
  assert.ok(!gridOf(app, 'row-2').className.includes('@[72rem]'))
  assert.equal(gridOf(app, 'row-2').style.getPropertyValue('--backroom-row'), 'minmax(0, 1fr) minmax(0, 1fr)')
})

test('a stack that empties drops out without remounting its sibling, and comes back', async () => {
  const app = await mount('/resources/articles/records/1/edit', rowed(), rowedApi(rowedData()))
  const notes = group(app, 'notes').querySelector('input, textarea')
  await app.type(notes, 'draft text')
  await app.click(group(app, 'priced').querySelector('input'))
  assert.deepEqual(stacksOf(app, 'row-1'), ['1'], 'stack 0 is gone, stack 1 keeps its index')
  assert.ok(group(app, 'notes').querySelector('input, textarea') === notes, 'the same input')
  assert.equal(notes.value, 'draft text')
  assert.equal(gridOf(app, 'row-1').className, 'grid items-start gap-4', 'one stack: one column')
  assert.equal(gridOf(app, 'row-1').style.getPropertyValue('--backroom-row'), '', 'and no template')
  assert.equal(app.$('[role=tab][aria-selected=true]')?.textContent, 'Main')
  await app.click(group(app, 'priced').querySelector('input'))
  assert.deepEqual(stacksOf(app, 'row-1'), ['0', '1'])
  assert.ok(group(app, 'notes').querySelector('input, textarea') === notes, 'still the same input')
  assert.ok(gridOf(app, 'row-1').className.includes('@[36rem]:grid-cols-'))
})

test('an aside that comes and goes leaves the main column mounted: focus, nodes and a chosen file stay', async () => {
  const named = { op: 'ne', col: 'name', val: '' }
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { panel: 'Basics' }),
    field('price', { type: ['integer', 'null'] }, { panel: 'Pricing' }),
    field('cover', { type: ['object', 'null'] }, { ...m17FileHints, panel: 'Pricing' }),
    field('notes', { type: ['string', 'null'] }, { panel: 'Inventory' }),
    field('memo', { type: ['string', 'null'] }, { panel: 'Side', visible_when: named }),
  ] })
  schema.resources[0].layout = {
    tabs: [],
    panels: [
      panel('Basics', { tab: null }),
      panel('Pricing', { tab: null, ...place('row-1', 0, 1) }),
      panel('Inventory', { tab: null, ...place('row-1', 1, 1) }),
      panel('Side', { tab: null, aside: true }),
    ],
    wide: false,
  }
  const uploaded = { status: 201, body: { upload: 'upl_cover', name: 'new.png', type: 'image/png', size: 3, expires_at: '2030-01-01T00:00:00Z' }, delay: 200 }
  const app = await mount('/resources/articles/new', schema, (method, path, body) => (path === '/uploads' ? uploaded : method === 'POST' ? { status: 201, body: written({ id: 7, ...body }) } : incidental(method, path)))
  assert.ok(group(app, 'memo') === undefined, 'no aside field yet')
  const notes = app.fieldInput('notes')
  const file = app.$('[data-file-input] input[type=file]')
  await m17Choose(app, 'new.png')
  const name = app.fieldInput('name')
  name.focus()
  await app.type(name, 'L')
  assert.ok(group(app, 'memo'), 'the aside field shows')
  assert.ok(app.fieldInput('name') === name && app.fieldInput('notes') === notes, 'the main column kept its nodes')
  assert.ok(app.$('[data-file-input] input[type=file]') === file, 'and the file field its own')
  assert.ok(app.dom.window.document.activeElement === name, 'focus stays in the field being typed in')
  await sleep(250)
  assert.match(app.$('[data-file-input]').textContent, /new\.png/, 'the upload finished in the same field')
  await app.type(name, '')
  assert.ok(group(app, 'memo') === undefined, 'the aside field goes')
  assert.ok(app.fieldInput('name') === name && app.fieldInput('notes') === notes, 'still the same nodes')
  assert.ok(app.dom.window.document.activeElement === name)
  await app.type(name, 'Lamp')
  await app.submit()
  await sleep(100)
  const created = app.writes().find((call) => call.method === 'POST' && call.path === '/resources/articles')
  assert.deepEqual(created?.body.cover, { upload: 'upl_cover' }, 'the chosen file is saved')
})

test('a 422 in a collapsed panel or a group in a row on another tab opens the tab and the panel and focuses the field', async () => {
  const app = await mount('/resources/articles/records/1/edit', rowed(), rejected({ extra: ['Too long.'], bit: ['Bad.'] }, [], rowedData()))
  const tabPanel = (name) => group(app, name).closest('[hidden], form')
  assert.equal(tabPanel('extra').hidden, true)
  assert.equal(group(app, 'extra').closest('details').open, false)
  await app.type(app.fieldInput('name'), 'Lamp 2')
  await app.submit()
  await sleep(100)
  assert.equal(tabPanel('extra').hidden, false, 'the tab of the first error opened')
  assert.equal(group(app, 'extra').closest('details').open, true, 'and its collapsed panel')
  assert.ok(app.dom.window.document.activeElement === group(app, 'extra').querySelector('input'), 'the field has focus')
  assert.equal(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('More')).textContent, 'More2', 'both errors badge the tab')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('Main')))
  assert.equal(tabPanel('bit').hidden, true)
  const entry = app.$$('[data-error-summary] li').find((item) => item.textContent.startsWith('bit'))
  await app.click(entry.querySelector('button'))
  await sleep(50)
  assert.equal(tabPanel('bit').hidden, false, 'the summary switched tabs')
  assert.ok(app.dom.window.document.activeElement === group(app, 'bit').querySelector('input'), 'to the field in the group')
  // Closed again by hand, the collapsed panel opens when the summary sends the person back to it.
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('Main')))
  group(app, 'extra').closest('details').open = false
  await app.click(app.$$('[data-error-summary] li').find((item) => item.textContent.startsWith('extra')).querySelector('button'))
  await sleep(50)
  assert.equal(tabPanel('extra').hidden, false)
  assert.equal(group(app, 'extra').closest('details').open, true, 'the summary opened the panel again')
  assert.ok(app.dom.window.document.activeElement === group(app, 'extra').querySelector('input'))
})

test('a field naming a tab the layout doesn\'t declare shows on the first tab, and its 422 never strands the form', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'main' }),
    field('code', { type: ['string', 'null'] }, { tab: 'man' }),
    field('audited', { type: ['string', 'null'] }, { tab: 'audit' }),
  ] })
  schema.resources[0].layout = { tabs: [{ key: 'main', label: 'Main' }, { key: 'audit', label: 'Audit' }], panels: [], wide: false }
  const data = { id: 1, name: 'Lamp', code: 'x', audited: null }
  const app = await mount('/resources/articles/records/1/edit', schema, rejected({ code: ['Bad code.'] }, [], data))
  const code = app.fieldInput('code')
  assert.ok(code && !code.closest('[hidden]'), 'drawn on the first tab')
  await app.type(app.fieldInput('name'), 'Lamp 2')
  await app.submit()
  await sleep(150)
  assert.deepEqual(app.$$('form [role=tab]').map((tab) => tab.textContent.replace(/\d+$/, '')), ['Main', 'Audit'], 'the tabs stay')
  assert.equal(app.$('form [role=tab][aria-selected=true]')?.textContent.replace(/\d+$/, ''), 'Main')
  assert.ok(app.fieldInput('name') && !app.fieldInput('name').closest('[hidden]'), 'the form still shows its fields')
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('code'), 'the field with the problem has focus')
  const shown = await mount('/resources/articles/records/1', schema, reading(data))
  assert.match(main(shown).textContent, /code/, 'the record page shows it too')
})

test('⌘S with errors in a row on another tab shows the summary and opens the tab and the panel', async () => {
  const app = await mount('/resources/articles/records/1/edit', rowed(), rejected({ extra: ['Too long.'], bit: ['Bad.'] }, [], rowedData()))
  const tabPanel = (name) => group(app, name).closest('[hidden], form')
  await app.type(app.fieldInput('name'), 'Lamp 2')
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true, cancelable: true }))
  await sleep(300)
  const entries = app.$$('[data-error-summary] li').map((item) => item.textContent)
  assert.ok(['extra', 'bit'].every((name) => entries.some((entry) => entry.startsWith(name))), `the summary lists both: ${entries}`)
  assert.equal(tabPanel('extra').hidden, false, 'the tab of the first error opened')
  assert.equal(group(app, 'extra').closest('details').open, true, 'and its collapsed panel')
})

test('the record page draws rows of cards, a group as a bare list, and a tab link lands on a tab with a row', async () => {
  const shown = await mount('/resources/articles/records/1', rowed(), rowedApi(rowedData()))
  assert.deepEqual(stacksOf(shown, 'row-1'), ['0', '1'])
  const price = shown.$('[data-backroom-target="field:price"]')
  assert.ok(cardOf(price)?.parentElement?.dataset.stack === '0', 'Pricing is a card in stack 0')
  assert.ok(price.parentElement.className.includes('@[24rem]:grid-cols-2'))
  const restock = shown.$('dl[data-group="restock"]')
  assert.ok(restock, 'the group is a list')
  assert.ok(cardOf(restock) === null, 'with no card')
  assert.ok(restock.parentElement.dataset.stack === '0')
  assert.ok(!restock.className.split(' ').includes('p-5'))
  assert.ok(restock.querySelector('h2, h3, summary') === null, 'and no header')
  assert.ok(shown.$('[data-backroom-target="field:cutoff"]').className.includes('@[24rem]:col-span-2'))
  const linked = await mount('/resources/articles/records/1?tab=field:more', rowed(), rowedApi(rowedData()))
  assert.ok(rowOf(linked, 'row-2'), 'the tab with the row')
  assert.ok(linked.$('[data-backroom-target="field:extra"]'))
})

test('panel titles in a row translate; a group\'s key is never shown, even when a catalog has it', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Pricing: 'Цены', Inventory: 'Склад', Basics: 'Основное', restock: 'ПОПОЛНЕНИЕ' } }
  const app = await mount('/resources/articles/records/1/edit', rowed(), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    if (shellRead(method, path)) return incidental(method, path)
    return rowedApi(rowedData())(method, path)
  }, { bootstrap: ruBootstrap })
  const headings = [...gridOf(app, 'row-1').querySelectorAll('h2')].map((heading) => heading.textContent)
  assert.deepEqual(headings, ['Цены', 'Склад'])
  assert.doesNotMatch(app.$('main').textContent, /ПОПОЛНЕНИЕ|restock/)
})

test('dialogs, page sections and the peek sheet stay flat for a resource with rows and groups', async () => {
  const withRows = (schema) => {
    const cities = schema.resources.find((resource) => resource.slug === 'cities')
    cities.fields.push(field('mayor', { type: ['string', 'null'] }, { panel: 'Office' }), field('area', { type: ['integer', 'null'] }, { panel: 'facts' }))
    cities.layout = { tabs: [], panels: [
      { ...panel('Office', place('row-1', 0, 1)), tab: null },
      { ...panel('facts', { group: true, ...place('row-1', 1, 1) }), tab: null },
    ], wide: true }
    return schema
  }
  const app = await mount('/resources/articles/new', withRows(m28bInline()), incidental)
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  const dialog = dialogForm(app)
  assert.ok(dialog.querySelector('[data-field="mayor"]'), 'the dialog has the row\'s fields')
  assert.ok(dialog.querySelector('[data-row], [data-stack], [data-group]') === null, 'drawn flat')

  const peeked = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { body: { data: { id: 3, name: 'Utrecht', mayor: 'Ada', area: 5 }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : null), { tweak: withRows })
  await peeked.click(cityLink(peeked).parentElement.querySelector('[data-peek]'))
  const sheet = peeked.$('[role=dialog] [data-peek-sheet]')
  assert.match(sheet.textContent, /Ada/)
  assert.ok(sheet.querySelector('[data-row], [data-stack], [data-group]') === null)

  const layout = { tabs: [], panels: [{ ...panel('Shop', place('row-1', 0, 1)), tab: null }, { ...panel('notes', { group: true, ...place('row-1', 1, 1) }), tab: null }], wide: true }
  const fields = [field('shop_name', { type: 'string' }, { panel: 'Shop' }), field('note', { type: 'string' }, { panel: 'notes' })]
  const page = await mount('/pages/ops', m17PageSchema([m17Section({ fields, layout })]), m17PageApi({ section: () => ({ body: m17Settings() }) }))
  const form = page.$('[data-section=settings] form') ?? page.$('form')
  assert.ok(form.querySelector('[data-field="note"]'))
  assert.ok(form.querySelector('[data-row], [data-stack], [data-group]') === null)
})

test('an action form and an inline child editor stay flat on a resource with rows and groups', async () => {
  const schema = rowed()
  schema.resources[0].actions = [actionEntry({ name: 'stamp', label: 'Stamp', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note' } } } })]
  const list = await mount('/resources/articles', schema, incidental)
  await list.click(list.$('header ~ * button[aria-label="More"], main button[aria-label="More"]'))
  await list.click(list.$$('[role=menuitem]').find((item) => item.textContent.includes('Stamp')))
  const action = list.$('[role=dialog] form')
  assert.ok(action.querySelector('input'), 'the action\'s input')
  assert.ok(action.querySelector('[data-row], [data-stack], [data-group]') === null, 'drawn flat')

  // The child's columns name the parent's row panel and group: the editor still lists them flat.
  const column = (name, panel) => field(name, { title: name, type: ['string', 'null'] }, { panel })
  const lines = field('lines', {
    title: 'Lines',
    type: 'object',
    additionalProperties: false,
    required: ['rows'],
    properties: {
      version: { type: 'string' },
      rows: { type: 'array', maxItems: 10, items: { type: 'object', additionalProperties: false, properties: { id: { type: 'integer' }, sku: column('sku', 'Pricing'), lot: column('lot', 'restock') } } },
    },
  }, { kind: 'inline_related', tab: 'main', panel: 'Inventory', inline: { resource: 'lines', key: 'id', foreign_key: 'article_id', order_by: 'position', max_items: 10, can_create: true, can_update: true, can_delete: true, reorderable: false } })
  const parent = rowed()
  parent.resources[0].fields.push(lines)
  const set = { rows: [{ id: 11, sku: 'A', lot: 'L1' }], version: 'set1', labels: {} }
  const app = await mount('/resources/articles/records/1/edit', parent, (method, path) =>
    method === 'GET' && path.startsWith('/resources/articles/records/1') ? { body: record(rowedData(), { inline: { lines: set } }) } : incidental(method, path))
  const editor = group(app, 'lines')
  assert.ok(editor.querySelector('fieldset[data-path]'), 'the child row is drawn')
  assert.ok(editor.closest('[data-row]'), 'inside the parent\'s row')
  assert.ok(editor.querySelector('[data-row], [data-stack], [data-group]') === null, 'its columns drawn flat')
})

// ── Spans that never add a track, and empty tabs ─────────────────────────────────────────────────

test('a span in an aside never asks for more than its two tracks, on the form and the record page', async () => {
  for (const path of ['/resources/articles/new', '/resources/articles/records/1']) {
    const app = await mount(path, asideSpan(), reading({ id: 1, name: 'N', status: 'open', owner: 'Ada' }))
    const status = app.$('[data-backroom-target="field:status"]')
    assert.ok(status.className.split(' ').includes('@[22rem]:col-span-2'), `${path}: ${status.className}`)
    assert.ok(!status.className.includes('sm:col-span'), path)
  }
})

test('a compact form clamps spans to its grid, and its footer spans every track', async () => {
  const wide = (schema) => {
    const cities = schema.resources.find((resource) => resource.slug === 'cities')
    cities.fields.push(field('region', { type: 'string' }, { span: 3, panel: 'Side' }), field('about', { type: 'string' }, { span: 'full' }))
    cities.layout = { tabs: [], panels: [{ name: 'Side', tab: null, columns: 2, aside: true, collapsed: false, description: null }], wide: true }
    return schema
  }
  const app = await mount('/resources/articles/new', wide(m28bInline()), incidental)
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  const single = dialogForm(app)
  assert.ok(!/col-span/.test(single.querySelector('[data-field="region"]').className), 'no column span in one column')
  assert.ok(single.querySelector('[data-field="about"]').className.includes('sm:col-span-full'), 'the full width is its one track')
  assert.ok(!single.innerHTML.includes('@[22rem]'), 'a dialog never gets the aside\'s classes')
  assert.ok(single.lastElementChild.className.split(' ').includes('col-span-full'), 'the footer')
  assert.ok(!single.lastElementChild.className.includes('sm:col-span-2'))
  const fields = [field('shop_name', { type: 'string' }, { span: 3 }), field('note', { type: 'string' }, { span: 4 }), field('about', { type: 'string' }, { span: 'full' })]
  const page = await mount('/pages/ops', m17PageSchema([m17Section({ fields })]), m17PageApi())
  const form = page.$('[data-section=settings] form') ?? page.$('form')
  assert.ok(form.className.includes('sm:grid-cols-2'), 'a two-column form')
  for (const name of ['shop_name', 'note']) {
    const cell = form.querySelector(`[data-field="${name}"]`).className
    assert.ok(cell.includes('sm:col-span-2') && !/col-span-[34]/.test(cell), `${name}: ${cell}`)
  }
  assert.ok(form.querySelector('[data-field="about"]').className.includes('sm:col-span-full'))
})

/** Tabs First (only a field hidden on create and the record page), Second, and Third (a field shown
 *  while the aside's `gate` is on); the aside holds `gate`. */
const gated = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'first', hide_on_create: true, hide_on_detail: true }),
    field('other', { type: 'string' }, { tab: 'second' }),
    field('gated_note', { type: ['string', 'null'] }, { tab: 'third', visible_when: { op: 'eq', col: 'gate', val: true } }),
    field('gate', { type: 'boolean' }, { panel: 'Status' }),
  ] })
  schema.resources[0].layout = {
    tabs: [{ key: 'first', label: 'First' }, { key: 'second', label: 'Second' }, { key: 'third', label: 'Third' }],
    panels: [{ name: 'Status', tab: null, columns: 2, aside: true, collapsed: false, description: null }],
    wide: true,
  }
  return schema
}
/** A tab's label without its error badge. */
const tabLabel = (tab) => tab.firstChild?.textContent ?? ''
const tabNames = (app) => app.$$('[role=tab]').map(tabLabel)
const selectedTab = (app) => {
  const tab = app.$('[role=tab][aria-selected=true]')
  return tab ? tabLabel(tab) : undefined
}
const tabButton = (app, name) => app.$$('[role=tab]').find((tab) => tabLabel(tab) === name)

test('the form offers only tabs with something to fill in, opens the first of them, and keeps the active one until left', async () => {
  const app = await mount('/resources/articles/new', gated(), incidental)
  assert.ok(app.$('[role=tablist]') === null, 'one tab with something in it: no tab bar')
  assert.ok(group(app, 'other').closest('[hidden]') === null, 'the form opened on Second')
  await app.click(group(app, 'gate').querySelector('input'))
  assert.deepEqual(tabNames(app), ['Second', 'Third'], 'a tab its condition fills appears')
  assert.equal(selectedTab(app), 'Second')
  await app.click(tabButton(app, 'Third'))
  assert.ok(group(app, 'gated_note').closest('[hidden]') === null)
  await app.click(group(app, 'gate').querySelector('input'))
  assert.deepEqual(tabNames(app), ['Second', 'Third'], 'the emptied active tab stays')
  assert.equal(selectedTab(app), 'Third')
  await app.click(tabButton(app, 'Second'))
  assert.ok(app.$('[role=tablist]') === null, 'left, it drops out')
})

test('the record page offers only later tabs with something to show, and a link to another opens Details', async () => {
  const api = reading({ id: 1, name: 'N', other: 'O', gated_note: 'G', gate: false })
  const app = await mount('/resources/articles/records/1', gated(), api)
  assert.ok(tabNames(app).includes('Second'))
  assert.ok(!tabNames(app).includes('Third'), 'its only field is hidden on this record')
  assert.ok(tabNames(app).includes('Details'), 'Details stays, empty or not')
  const second = await mount('/resources/articles/records/1?tab=field:second', gated(), api)
  assert.equal(selectedTab(second), 'Second', 'a link to a tab with something still opens it')
  assert.ok(second.$('[data-backroom-target="field:other"]'))
  const third = await mount('/resources/articles/records/1?tab=field:third', gated(), api)
  assert.equal(selectedTab(third), 'Details', 'a link to a pruned tab opens Details')
  // With nothing to show on the first tab either, Details stays: it also holds widgets and panels.
  const bare = gated()
  bare.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'id')['x-admin'].hide_on_detail = true
  const empty = await mount('/resources/articles/records/1', bare, api)
  assert.ok(tabNames(empty).includes('Details'), 'Details stays when its own tab is empty')
  assert.equal(selectedTab(empty), 'Details')
  assert.ok(empty.$('[data-backroom-target="field:other"]') === null, 'Second stays its own tab')
})
