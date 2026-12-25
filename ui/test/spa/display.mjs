// SPA tests: display elements (`.display_element(..)`), one field's value drawn by an extension
// element in list cells, related cells, the record page, the peek sheet and form asides.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { countOf, incidental, isCount, listBody, mount, record, shellRead, sleep, test, testUrl } from './harness.mjs'
import { M32_WIDGET_PROPS, field, group, m32Boot, m32Define, m32Until, manifest, popTo, relatedList, resourceEntry, valueCard, widgetItem, widgetSlot, withDashboard, withTrash } from './fixtures.mjs'

/** What a display element is given: these five properties, nothing else. */
const SHOWN = ['value', 'label', 'schema', 'context', 'host']
const TAG = 'ext-show'

const PANELS = [
  { name: 'Main', tab: null, columns: 2, aside: false, collapsed: false, description: null },
  { name: 'Side', tab: null, columns: 1, aside: true, collapsed: false, description: null },
]
const LATEST = relatedList({ key: 'latest.comments.article_id', kind: 'latest', resource: 'comments', field: 'article_id', label: 'Latest comment', columns: null, query_template: 'filter[article_id][eq]={key}&sort=-id&per_page=1' })

/**
 * Articles with a computed object `summary` (in the aside on forms) drawn by `ext-show`, a
 * belongs-to `parent_id` (its peek button opens the peek sheet), and comments whose `mood` is
 * drawn by `ext-show` too, in a has-many tab and a latest panel.
 */
function m51Schema({ summary = {}, mood = {}, fields = [], tag = TAG } = {}) {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true, panel: 'Main' }),
      field('title', { type: 'string' }, { show_in_list: true, required: true, panel: 'Main' }),
      field('status', { type: 'string', enum: ['draft', 'shipped'] }, { show_in_list: true, panel: 'Main' }),
      field('parent_id', { type: ['integer', 'null'] }, { show_in_list: true, relation_kind: 'belongs_to', relation: { target_resource: 'articles', display_field: 'title' }, panel: 'Main' }),
      field('summary', { type: ['object', 'null'] }, { show_in_list: true, writable: false, read_only: true, computed: true, panel: 'Side', display_element: { tag }, ...summary }),
      ...fields,
    ],
  })
  const articles = schema.resources[0]
  Object.assign(articles, { title_field: 'title', layout: { tabs: [], panels: PANELS, wide: true }, depends_on: ['comments'] })
  articles.related = [relatedList({ key: 'related.comments.article_id', resource: 'comments', field: 'article_id', label: 'Comments' }), LATEST]
  schema.resources.push(resourceEntry({
    slug: 'comments', label: 'Comment', plural_label: 'Comments', id_field: 'id', title_field: 'text', depends_on: ['articles'],
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('text', { type: 'string' }, { show_in_list: true, required: true }),
      field('article_id', { type: ['integer', 'string', 'null'] }, { show_in_list: true, filterable: true, relation: { target_resource: 'articles', display_field: 'title' } }),
      field('mood', { type: ['string', 'null'] }, { show_in_list: true, display_element: { tag }, ...mood }),
    ],
  }))
  return schema
}

const ROWS = [
  { id: 1, title: 'One', status: 'draft', parent_id: 2, summary: { step: 1 } },
  { id: 2, title: 'Two', status: 'shipped', parent_id: null, summary: { step: 2 } },
]
const COMMENTS = [{ id: 9, text: 'Fine', article_id: 1, mood: 'calm' }, { id: 8, text: 'Late', article_id: 1, mood: 'cross' }]
const LABELS = { parent_id: { 2: 'Two' } }

/** The API behind `m51Schema`: `rows` for the articles, `comments` for every comment list. */
const m51Api = ({ rows = () => ROWS, comments = () => COMMENTS, write } = {}) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (isCount(path)) return countOf(rows().length)
  if (method !== 'GET') return write?.(method, path, body) ?? { body: { data: rows()[0], version: 'v2', links: {} } }
  if (path.startsWith('/resources/comments')) return { body: listBody(comments()) }
  if (/^\/resources\/[^/]+\/options/.test(path)) return { body: { data: [] } }
  const one = /^\/resources\/articles\/records\/(\d+)/.exec(path)
  if (one) return { body: record(rows().find((row) => String(row.id) === one[1]), { labels: LABELS }) }
  if (path.startsWith('/resources/articles')) return { body: listBody(rows(), { labels: LABELS }) }
  return incidental(method, path)
}

/** Mounts `path` with `ext-show` declared, and defined as a recorder unless `define` is false. */
const m51Mount = (path, { schema = m51Schema(), api = m51Api(), define = true, hooks, extra = [], columns, before } = {}) =>
  mount(path, schema, api, {
    bootstrap: m32Boot([TAG, ...extra]),
    before: (window) => {
      if (columns) window.localStorage.setItem('backroom:columns:user:1:articles', JSON.stringify({ on: columns, off: [] }))
      before?.(window)
      if (define) m32Define(window, TAG, SHOWN, hooks)
    },
  })

const shown = (app, within = '') => app.$$(`${within} ${TAG}`.trim())
const contextOf = (element) => ({ ...element.values.context })
const extensions = (app) => app.dom.window.__backroomExtensions

test('a live display element draws the value in an index cell, a related cell, the record, the peek and the aside', async () => {
  const list = await m51Mount('/resources/articles')
  const cells = shown(list, 'tbody')
  assert.equal(cells.length, 2, 'one element per row')
  const first = cells[0]
  assert.deepEqual(first.values.value, { step: 1 })
  assert.equal(first.values.label, null)
  assert.equal(first.values.schema['x-admin'].name, 'summary')
  assert.deepEqual(contextOf(first), { panel: 'main', resource: 'articles', recordId: '1', field: 'summary', placement: 'index', locale: 'en', theme: 'light' })
  assert.deepEqual([...new Set(first.sets)].sort(), [...SHOWN].sort(), 'exactly value, label, schema, context and host')
  // Anything else, the row above all, would land as a plain own property the recorder never sees.
  assert.deepEqual(Object.keys(first).filter((key) => !['values', 'sets', 'atConnect'].includes(key)), [], 'no undeclared property, such as the row')
  assert.equal(contextOf(cells[1]).recordId, '2')

  // The peek sheet, from the row's belongs-to link.
  await list.click(list.$('tbody tr [data-peek]'))
  await m32Until(() => list.$('[data-peek-sheet] ext-show'))
  const peeked = list.$('[data-peek-sheet] ext-show')
  assert.deepEqual(peeked.values.value, { step: 2 })
  assert.deepEqual(contextOf(peeked), { panel: 'main', resource: 'articles', recordId: '2', field: 'summary', placement: 'peek', locale: 'en', theme: 'light' })

  // The record page, and the latest panel's related cell.
  const page = await m51Mount('/resources/articles/records/1')
  await m32Until(() => page.$('[data-latest] ext-show'))
  const detail = page.$('main dd ext-show')
  assert.ok(detail, 'the record page mounts it')
  assert.deepEqual(detail.values.value, { step: 1 })
  assert.deepEqual(contextOf(detail), { panel: 'main', resource: 'articles', recordId: '1', field: 'summary', placement: 'detail', locale: 'en', theme: 'light' })
  const latest = page.$('[data-latest] ext-show')
  assert.equal(latest.values.value, 'calm')
  assert.deepEqual(contextOf(latest), { panel: 'main', resource: 'comments', recordId: '9', field: 'mood', placement: 'related', locale: 'en', theme: 'light' })

  // The related tab.
  const tab = await m51Mount('/resources/articles/records/1?tab=related.comments.article_id')
  await m32Until(() => tab.$$('main tbody ext-show').length === 2)
  const related = tab.$$('main tbody ext-show')
  assert.deepEqual(related.map((element) => element.values.value), ['calm', 'cross'])
  assert.deepEqual(related.map((element) => contextOf(element).recordId), ['9', '8'])
  assert.ok(related.every((element) => contextOf(element).placement === 'related'))

  // An edit form's aside.
  const edit = await m51Mount('/resources/articles/records/1/edit')
  const aside = group(edit, 'summary')
  assert.ok(aside.hasAttribute('data-aside-value'))
  const asideElement = aside.querySelector(TAG)
  assert.ok(asideElement, 'the aside value mounts it')
  assert.deepEqual(asideElement.values.value, { step: 1 })
  assert.deepEqual(contextOf(asideElement), { panel: 'main', resource: 'articles', recordId: '1', field: 'summary', placement: 'aside', locale: 'en', theme: 'light' })
})

test('a create form\'s aside draws a stored read-only field\'s default with recordId null', async () => {
  const prefs = field('prefs', { type: ['object', 'null'], default: { lines: 2 } }, { writable: false, panel: 'Side', display_element: { tag: TAG } })
  const create = await m51Mount('/resources/articles/new', { schema: m51Schema({ fields: [prefs] }), api: m51Api({ write: () => ({ status: 201, body: { data: { id: 3 }, version: 'v1', links: {} } }) }) })
  assert.equal(group(create, 'summary'), undefined, 'a computed field is never on create')
  const element = group(create, 'prefs')?.querySelector(TAG)
  assert.ok(element, 'the default is drawn by the element')
  assert.deepEqual(element.values.value, { lines: 2 })
  assert.deepEqual(contextOf(element), { panel: 'main', resource: 'articles', recordId: null, field: 'prefs', placement: 'aside', locale: 'en', theme: 'light' })
})

test('the host is four frozen members shared by every cell of the tag; the mark is data-backroom-display in a span', async () => {
  const app = await m51Mount('/resources/articles')
  const [one, two] = shown(app, 'tbody')
  const host = one.values.host
  assert.deepEqual(Object.keys(host).sort(), ['abi', 'adoptedStyleSheets', 'nonce', 'stylesheets'])
  assert.equal(host.abi, 1)
  assert.ok(Object.isFrozen(host))
  assert.ok(host === two.values.host, 'one host object for the tag')
  assert.ok(one.atConnect.host === host, 'the display host from the first connection, never a full one')
  assert.equal(extensions(app).stats().hosts, 0, 'no full host is built for a display element')
  assert.ok(one.hasAttribute('data-backroom-display'))
  assert.equal(one.hasAttribute('data-backroom-element'), false)
  assert.equal(one.parentElement.tagName, 'SPAN')
  assert.ok(one.parentElement.hasAttribute('data-backroom-display-slot'))
})

/** Runs `run` with `console[level]` recorded: each call's arguments. */
async function quietly(level, run) {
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
const about = (calls, tag) => calls.filter((args) => args.some((arg) => String(arg).includes(`\`${tag}\``)))

test('on the record page a display element wins over .element(), which is its fallback, then the built-in value; the form edits with .element()', async () => {
  const note = (extra = {}) => field('note', { type: ['string', 'null'] }, { panel: 'Main', element: 'ext-ctl', display_element: { tag: TAG }, ...extra })
  const schema = m51Schema({ fields: [note()] })
  const rows = () => ROWS.map((row) => ({ ...row, note: `note ${row.id}` }))
  const throws = { construct() { throw new Error('broken') } }
  const live = await mount('/resources/articles/records/1', schema, m51Api({ rows }), {
    bootstrap: m32Boot([TAG, 'ext-ctl']),
    before: (window) => { m32Define(window, TAG, SHOWN); m32Define(window, 'ext-ctl', ['value', 'schema', 'disabled', 'readOnly', 'invalid', 'required', 'labels', 'context', 'host']) },
  })
  assert.ok(live.$$('main dd ext-show').some((element) => element.values.value === 'note 1'), 'the display tag')
  assert.equal(live.$$('main dd ext-ctl').length, 0, 'not the control')

  const errors = await quietly('error', async () => {
    const broken = await mount('/resources/articles/records/1', schema, m51Api({ rows }), {
      bootstrap: m32Boot([TAG, 'ext-ctl']),
      before: (window) => { m32Define(window, TAG, SHOWN, throws); m32Define(window, 'ext-ctl', ['value', 'schema', 'disabled', 'readOnly', 'invalid', 'required', 'labels', 'context', 'host']) },
    })
    await sleep(100)
    assert.equal(broken.$$(`main ${TAG}`).length, 0, 'the broken display tag is gone')
    const control = broken.$('main dd ext-ctl')
    assert.ok(control, 'the .element() shows instead')
    assert.equal(control.values.readOnly, true)
    assert.equal(control.values.value, 'note 1')
  })
  assert.equal(about(errors, TAG).length, 1, 'logged once')

  await quietly('error', async () => {
    const both = await mount('/resources/articles/records/1', schema, m51Api({ rows }), {
      bootstrap: m32Boot([TAG, 'ext-ctl']),
      before: (window) => { m32Define(window, TAG, SHOWN, throws); m32Define(window, 'ext-ctl', ['value', 'schema', 'context', 'host', 'readOnly', 'disabled', 'invalid', 'required', 'labels'], throws) },
    })
    await sleep(100)
    assert.equal(both.$$(`main ${TAG}, main ext-ctl`).length, 0)
    assert.match(both.$('main').textContent, /note 1/, 'the built-in value')
  })

  const absent = await mount('/resources/articles/records/1', schema, m51Api(), {
    bootstrap: m32Boot([TAG, 'ext-ctl']),
    before: (window) => { m32Define(window, TAG, SHOWN); m32Define(window, 'ext-ctl', ['value', 'schema', 'context', 'host', 'readOnly', 'disabled', 'invalid', 'required', 'labels']) },
  })
  assert.equal(absent.$$('main ext-show').filter((element) => element.values.schema['x-admin'].name === 'note').length, 0, 'an absent key mounts neither')
  assert.equal(absent.$$('main ext-ctl').length, 0)

  const edit = await mount('/resources/articles/records/1/edit', schema, m51Api({ rows }), {
    bootstrap: m32Boot([TAG, 'ext-ctl']),
    before: (window) => { m32Define(window, TAG, SHOWN); m32Define(window, 'ext-ctl', ['value', 'schema', 'context', 'host', 'readOnly', 'disabled', 'invalid', 'required', 'labels']) },
  })
  const editor = group(edit, 'note')
  assert.ok(editor.querySelector('ext-ctl'), 'the form edits with .element()')
  assert.ok(editor.querySelector(TAG) === null)
})

test('an undeclared tag and an undefined one show the built-in value; a definition replaces it in place', async () => {
  const undeclared = await mount('/resources/articles', m51Schema({ tag: 'ext-gone' }), m51Api(), { bootstrap: m32Boot([TAG]), before: (window) => m32Define(window, 'ext-gone', SHOWN) })
  assert.equal(undeclared.$$('tbody ext-gone').length, 0, 'never mounted though defined')
  assert.match(undeclared.$('tbody tr').textContent, /step/, 'the built-in value')

  const app = await m51Mount('/resources/articles', { define: false })
  const cell = app.$('tbody tr').querySelectorAll('td')
  const before = [...cell].find((td) => /step/.test(td.textContent))
  assert.ok(before, 'the built-in value until it is defined')
  m32Define(app.dom.window, TAG, SHOWN)
  await m32Until(() => shown(app, 'tbody').length === 2)
  const element = shown(app, 'tbody')[0]
  assert.ok(element.closest('td') === before, 'the same cell')
  assert.doesNotMatch(before.textContent, /step/)
})

test('a mount that fails on connection or in a later setter leaves the element it built without its value and label', async () => {
  // The status column's element gets an option label; the summary's gets null.
  const schema = () => {
    const built = m51Schema()
    built.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'status')['x-admin'].display_element = { tag: TAG }
    return built
  }
  const failing = {
    connectedCallback: (kept, labels) => ({ construct(element) { kept.push(element) }, set(_, name, value) { if (name === 'label' && value) labels.push(value) }, connect() { throw new Error('no connection') } }),
    'the context setter': (kept, labels) => ({ construct(element) { kept.push(element) }, set(_, name, value) { if (name === 'label' && value) labels.push(value); if (name === 'context') throw new Error('no context') } }),
  }
  // Both cases first, so a failure names each one that kept something.
  const outcomes = {}
  for (const [how, hooks] of Object.entries(failing)) {
    const kept = []
    const labels = []
    await quietly('error', async () => {
      const app = await m51Mount('/resources/articles', { schema: schema(), hooks: hooks(kept, labels), columns: ['status'] })
      await m32Until(() => kept.length > 0 && shown(app).length === 0)
    })
    assert.ok(labels.length > 0, `${how}: a label was set before the failure`)
    assert.ok(kept.every((element) => !element.isConnected), `${how}: no element stays`)
    outcomes[how] = kept.filter((element) => element.values.value != null || element.values.label != null).length
  }
  assert.deepEqual(outcomes, { connectedCallback: 0, 'the context setter': 0 }, 'no kept element holds its value or label')
})

test('a broken tag falls back in every placement, logged once; an absent key mounts nothing; null mounts with value null', async () => {
  let app
  const errors = await quietly('error', async () => {
    app = await m51Mount('/resources/articles', { hooks: { construct() { throw new Error('broken') } } })
    await sleep(100)
  })
  assert.equal(shown(app).length, 0, 'no element')
  assert.equal(app.$$('tbody tr').filter((row) => /step/.test(row.textContent)).length, 2, 'every cell shows the built-in value')
  assert.equal(about(errors, TAG).length, 1, 'logged once')

  const rows = () => [{ id: 1, title: 'One', status: 'draft', parent_id: null }, { id: 2, title: 'Two', status: 'draft', parent_id: null, summary: null }]
  const sparse = await m51Mount('/resources/articles', { api: m51Api({ rows }) })
  const elements = shown(sparse, 'tbody')
  assert.equal(elements.length, 1, 'only the row with the key')
  assert.equal(elements[0].values.value, null)
  assert.equal(contextOf(elements[0]).recordId, '2')
  const first = sparse.$$('tbody tr')[0]
  assert.ok([...first.querySelectorAll('td')].some((td) => td.textContent === '—'), 'the dash')
})

test('label is an enum\'s option label (or humanized), a choice\'s or a labelled boolean\'s; null for a plain string and null', async () => {
  const fields = [
    field('stage', { type: 'string', enum: ['in_transit', 'done'], oneOf: [{ const: 'done', title: 'Delivered' }] }, { show_in_list: true, display_element: { tag: TAG } }),
    field('level', { type: 'integer', oneOf: [{ const: 1, title: 'Low' }, { const: 2, title: 'High' }] }, { show_in_list: true, display_element: { tag: TAG } }),
    field('flag', { type: 'boolean', oneOf: [{ const: true, title: 'On' }, { const: false, title: 'Off' }] }, { show_in_list: true, display_element: { tag: TAG } }),
    field('code', { type: ['string', 'null'] }, { show_in_list: true, display_element: { tag: TAG } }),
  ]
  const rows = () => [
    { id: 1, title: 'One', status: 'draft', parent_id: null, summary: {}, stage: 'in_transit', level: 2, flag: false, code: 'A' },
    { id: 2, title: 'Two', status: 'draft', parent_id: null, summary: {}, stage: 'done', level: 1, flag: true, code: null },
    { id: 3, title: 'Three', status: 'draft', parent_id: null, summary: {}, stage: null, level: null, flag: null, code: 'C' },
  ]
  const app = await m51Mount('/resources/articles', { schema: m51Schema({ fields }), api: m51Api({ rows }) })
  const labels = (id) => Object.fromEntries(shown(app, 'tbody').filter((element) => contextOf(element).recordId === id).map((element) => [contextOf(element).field, element.values.label]))
  assert.deepEqual(labels('1'), { summary: null, stage: 'In transit', level: 'High', flag: 'Off', code: null })
  assert.deepEqual(labels('2'), { summary: null, stage: 'Delivered', level: 'Low', flag: 'On', code: null })
  assert.deepEqual(labels('3'), { summary: null, stage: null, level: null, flag: null, code: null }, 'null, never "Null"')
})

const many = (count, from = 1) => Array.from({ length: count }, (_, index) => ({ id: from + index, title: `Row ${from + index}`, status: 'draft', parent_id: null, summary: { n: from + index } }))

test('page 2 shows page 2\'s values; page 1\'s elements are unmounted and cleared', async () => {
  const all = many(30)
  const api = (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (isCount(path)) return countOf(30)
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return { body: listBody(all.slice((page - 1) * 25, page * 25), { page, total: 30 }) }
  }
  const app = await m51Mount('/resources/articles', { api })
  const first = shown(app, 'tbody')
  assert.equal(first.length, 25)
  await app.click(app.$('button[aria-label="Next page"]'))
  await m32Until(() => shown(app, 'tbody').length === 5)
  assert.deepEqual(shown(app, 'tbody').map((element) => element.values.value.n), [26, 27, 28, 29, 30])
  assert.deepEqual(shown(app, 'tbody').map((element) => contextOf(element).recordId), ['26', '27', '28', '29', '30'])
  assert.ok(first.every((element) => !element.isConnected), 'page 1\'s elements left')
  assert.ok(first.every((element) => element.values.value === null && element.values.label === null), 'and were cleared')
})

test('a field hidden by its visible_when arms no undefined-tag warning on the record, in the peek or in the form\'s aside', async () => {
  // `ext-later` is declared and never defined: only a field drawn now may wait for it.
  const later = (val) => m51Schema({ summary: { display_element: { tag: 'ext-later' }, visible_when: { op: 'eq', col: 'status', val } } })
  const before = (window) => { window.__backroomUndefinedWarnMs = 100 }
  const hidden = await quietly('warn', async () => {
    const page = await m51Mount('/resources/articles/records/1', { schema: later('never'), extra: ['ext-later'], before })
    await page.click(page.$('main [data-peek]'))
    await m32Until(() => page.$('[data-peek-sheet] dd'))
    await sleep(300)
    const edit = await m51Mount('/resources/articles/records/1/edit', { schema: later('never'), extra: ['ext-later'], before })
    assert.ok(!group(edit, 'summary'), 'the aside hides it')
    await sleep(300)
  })
  assert.equal(about(hidden, 'ext-later').length, 0, 'no warning for a hidden field')
  // The same field shown does warn, on each of the three (in the peek of record 2 from record 1,
  // whose own status hides it on the page).
  for (const [path, peek] of [['/resources/articles/records/1', false], ['/resources/articles/records/1', true], ['/resources/articles/records/1/edit', false]]) {
    const rows = () => ROWS.map((row) => ({ ...row, status: peek && row.id === 1 ? 'shipped' : 'draft' }))
    const shownNow = await quietly('warn', async () => {
      const app = await m51Mount(path, { schema: later('draft'), extra: ['ext-later'], before, api: m51Api({ rows }) })
      if (peek) {
        await app.click(app.$('main [data-peek]'))
        await m32Until(() => app.$('[data-peek-sheet] dd'))
      }
      await sleep(300)
    })
    assert.ok(about(shownNow, 'ext-later').length > 0, `${path}${peek ? ' (peek)' : ''}: a shown field warns`)
  }
})

test('hiding the display column unmounts its elements and arms no warning for it; hiding a source column keeps the value', async () => {
  let app
  const warnings = await quietly('warn', async () => {
    app = await m51Mount('/resources/articles')
    const cells = shown(app, 'tbody')
    assert.equal(cells.length, 2)
    await app.click(app.button('Columns'))
    await app.click(app.$('[data-columns-menu] input[aria-label="status"]'))
    assert.equal(shown(app, 'tbody').length, 2, 'a source column off keeps the value')
    await app.click(app.$('[data-columns-menu] input[aria-label="summary"]'))
    assert.equal(shown(app).length, 0, 'the display column off unmounts its elements')
    assert.ok(cells.every((element) => !element.isConnected && element.values.value === null))
    assert.equal(extensions(app).stats().mounts, 0)
  })
  assert.equal(about(warnings, TAG).length, 0)

  const hidden = await quietly('warn', async () => {
    const before = (window) => {
      window.__backroomUndefinedWarnMs = 100
      window.localStorage.setItem('backroom:columns:user:1:articles', JSON.stringify({ on: [], off: ['summary'] }))
    }
    const quiet = await mount('/resources/articles', m51Schema({ tag: 'ext-later' }), m51Api(), { bootstrap: m32Boot(['ext-later']), before })
    await sleep(300)
    assert.equal(quiet.$$('ext-later').length, 0)
  })
  assert.equal(about(hidden, 'ext-later').length, 0, 'a hidden column holds no tag')
})

test('a revalidation that reorders and changes the rows leaves every element with its row\'s value, label and record', async () => {
  let rows = many(3)
  const app = await m51Mount('/resources/articles', { api: m51Api({ rows: () => rows }) })
  const before = shown(app, 'tbody')
  rows = [{ ...rows[2], summary: { n: 33 } }, { ...rows[0], summary: { n: 11 } }, { ...rows[1], summary: { n: 22 } }]
  app.dom.window.__backroomCache.afterWrite('articles')
  await m32Until(() => shown(app, 'tbody')[0]?.values.value?.n === 33)
  const after = app.$$('tbody tr').map((row) => [row.querySelector('td')?.textContent, row.querySelector(TAG)])
  for (const [, element] of after) {
    const row = rows.find((candidate) => String(candidate.id) === contextOf(element).recordId)
    assert.deepEqual(element.values.value, row.summary, `row ${row.id}`)
  }
  assert.deepEqual(after.map(([, element]) => contextOf(element).recordId), ['3', '1', '2'])
  assert.ok(before.length === 3)
})

test('a sign-out and an identity reset unmount and clear every display element', async () => {
  let out = false
  const app = await m51Mount('/resources/articles', { api: (method, path) => (out && !shellRead(method, path) ? { status: 401, body: { error: { code: 'unauthenticated', message: 'Out.' } } } : m51Api()(method, path)) })
  assert.equal(shown(app).length, 2)
  out = true
  app.dom.window.__backroomCache.afterWrite('articles')
  await m32Until(() => shown(app).length === 0)
  assert.equal(shown(app).length, 0)
  assert.equal(extensions(app).stats().mounts, 0)

  const reset = await m51Mount('/resources/articles', { api: m51Api({ rows: () => many(2) }) })
  const old = shown(reset)
  reset.dom.window.__backroomCache.setRevision('"other"')
  await m32Until(() => old.every((element) => !element.isConnected))
  assert.ok(old.every((element) => !element.isConnected && element.values.value === null), 'the old identity\'s elements left, cleared')
  await m32Until(() => shown(reset).length === 2)
  assert.ok(shown(reset).every((element) => !old.includes(element)), 'the refetched rows mount new ones')
})

test('a permission change that drops the field unmounts and clears its elements; a throwing clear logs once and keeps the tag', async () => {
  let schema = m51Schema()
  const hooks = { set(element, name, value) { if (name === 'value' && value === null && element.values.value?.n === 2) throw new Error('no clear') } }
  let app
  const errors = await quietly('error', async () => {
    app = await mount('/resources/articles', () => schema, m51Api({ rows: () => many(2) }), { bootstrap: m32Boot([TAG]), before: (window) => m32Define(window, TAG, SHOWN, hooks) })
    const cells = shown(app, 'tbody')
    assert.equal(cells.length, 2)
    // The throwing element holds a label too (as an enum's would): its clear must not depend on
    // the value's.
    const throwing = cells.find((element) => element.values.value?.n === 2)
    throwing.values.label = 'Two'
    schema = m51Schema()
    schema.resources[0].fields = schema.resources[0].fields.filter((candidate) => candidate['x-admin'].name !== 'summary')
    app.dom.window.__backroomCache.revoke('item:unrelated')
    await m32Until(() => shown(app).length === 0)
    assert.ok(cells.every((element) => !element.isConnected))
    assert.equal(cells[0].values.value, null)
    assert.equal(cells[0].values.label, null)
    assert.equal(throwing.values.label, null, 'the label clears though the value\'s setter threw')
  })
  const cleared = errors.filter(([text]) => String(text).includes('failed to clear its value'))
  assert.equal(cleared.length, 1, 'one error for the throwing clear')
  assert.equal(errors.length, 1, 'and nothing marks the tag broken')
  popTo(app, '/resources/comments')
  await m32Until(() => shown(app, 'tbody').length === 2)
  assert.equal(shown(app, 'tbody').length, 2, 'the tag still mounts')
})

test('leaving the list, closing the peek and leaving the record leave no element and no mount', async () => {
  const app = await m51Mount('/resources/articles')
  assert.equal(extensions(app).stats().mounts, 2)
  await app.click(app.$('tbody tr [data-peek]'))
  await m32Until(() => app.$('[data-peek-sheet] ext-show'))
  assert.equal(extensions(app).stats().mounts, 3)
  app.$('[data-peek-sheet]').dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await m32Until(() => app.$('[data-peek-sheet]') === null)
  assert.equal(extensions(app).stats().mounts, 2, 'the peek\'s element left')
  popTo(app, '/resources/articles/records/1')
  await m32Until(() => app.$('main dd ext-show'))
  popTo(app, '/')
  await m32Until(() => shown(app).length === 0)
  assert.equal(shown(app).length, 0)
  assert.equal(extensions(app).stats().mounts, 0)
  assert.equal(extensions(app).stats().lifetimes, 0)
})

test('on the record and the peek, a visible_when that turns false unmounts the element', async () => {
  let status = 'shipped'
  const rows = () => [{ id: 1, title: 'One', status, parent_id: 2, summary: { step: 1 } }, { id: 2, title: 'Two', status, parent_id: null, summary: { step: 2 } }]
  const schema = m51Schema({ summary: { visible_when: { op: 'eq', col: 'status', val: 'shipped' } } })
  const app = await m51Mount('/resources/articles/records/1', { schema, api: m51Api({ rows }) })
  const detail = app.$('main dd ext-show')
  assert.ok(detail)
  await app.click(app.$('main [data-peek]'))
  await m32Until(() => app.$('[data-peek-sheet] ext-show'))
  const peeked = app.$('[data-peek-sheet] ext-show')
  status = 'draft'
  app.dom.window.__backroomCache.afterWrite('articles')
  await m32Until(() => !detail.isConnected && !peeked.isConnected)
  assert.ok(!detail.isConnected && detail.values.value === null, 'the record\'s element left, cleared')
  assert.ok(!peeked.isConnected && peeked.values.value === null, 'the peek\'s too')
  assert.equal(app.$$('main dd ext-show, [data-peek-sheet] ext-show').length, 0)
})

const KIT = testUrl('../test-dist/kit/v1/kit.js')

/** Runs `fn(kit)` with the page's `customElements` as the global one, as a browser module has it. */
async function withKit(app, fn) {
  const kit = await import(KIT.href)
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'customElements')
  globalThis.customElements = app.dom.window.customElements
  try {
    return await fn(kit)
  } finally {
    if (saved) Object.defineProperty(globalThis, 'customElements', saved)
    else delete globalThis.customElements
  }
}

test('a throw in a kit element\'s render leaves it mounted and the page alive; a throw in a raw setter breaks the tag', async () => {
  let rows = many(2)
  const app = await m51Mount('/resources/articles', { api: m51Api({ rows: () => rows }), define: false })
  const reported = []
  app.dom.window.reportError = (error) => reported.push(error.message) // a browser's, which jsdom lacks
  await withKit(app, (kit) => kit.defineDisplay(TAG, { render(el, update) { if (!update.first) throw new Error('render failed') } }))
  await m32Until(() => shown(app, 'tbody').length === 2)
  const before = shown(app, 'tbody')
  await quietly('error', async () => {
    rows = many(2).map((row) => ({ ...row, summary: { n: row.id * 10 } }))
    app.dom.window.__backroomCache.afterWrite('articles')
    await m32Until(() => shown(app, 'tbody')[0]?.value?.n === 10)
    await sleep(50)
  })
  assert.ok(reported.includes('render failed'), `reported: ${reported}`)
  assert.ok(shown(app, 'tbody').every((element, index) => element === before[index] && element.isConnected), 'still mounted')
  assert.equal(app.$$('tbody tr').length, 2, 'the page is alive')

  let raw
  const errors = await quietly('error', async () => {
    raw = await m51Mount('/resources/articles', { api: m51Api({ rows: () => many(2) }), hooks: { set(_, name, value) { if (name === 'value' && value?.n === 2) throw new Error('setter') } } })
    await sleep(100)
  })
  assert.equal(shown(raw).length, 0, 'the tag broke: every cell falls back')
  assert.equal(about(errors, TAG).length, 1)
})

test('a field link wraps the element in the list, record, peek and aside; link_label shows the label\'s text', async () => {
  const link = { href: '/admin/resources/comments', external: false, spa: '/resources/comments' }
  const external = { href: 'https://carrier.example.com/t/1', external: true, spa: null }
  const schema = m51Schema({ summary: { link: true, hints: { copyable: true } } })
  const rows = () => ROWS.map((row) => ({ ...row, parent_id: row.id === 1 ? 2 : null }))
  const api = (method, path, body) => {
    if (!shellRead(method, path) && method === 'GET' && path.startsWith('/resources/articles') && !isCount(path) && !/options/.test(path)) {
      const reply = m51Api({ rows })(method, path, body)
      return { body: { ...reply.body, links: { 1: { summary: link }, 2: { summary: external } } } }
    }
    return m51Api({ rows })(method, path, body)
  }
  const app = await m51Mount('/resources/articles', { schema, api })
  const [first, second] = shown(app, 'tbody')
  assert.equal(first.closest('a')?.getAttribute('href'), '/admin/resources/comments', 'the link wraps the element')
  assert.equal(second.closest('a')?.getAttribute('href'), 'https://carrier.example.com/t/1')
  assert.ok(second.closest('a').querySelector('svg'), 'with the external icon')
  assert.ok(first.closest('td').querySelector('[data-copy]'), 'the copy button stays beside it')
  await app.click(first)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/comments', 'the click is the link\'s')

  for (const [path, within] of [['/resources/articles/records/1', 'main dd'], ['/resources/articles/records/1/edit', '[data-aside-value]']]) {
    const page = await m51Mount(path, { schema, api })
    const element = page.$(`${within} ${TAG}`)
    assert.equal(element?.closest('a')?.getAttribute('href'), '/admin/resources/comments', path)
    assert.ok(element.closest(within.split(' ').at(-1)).querySelector('[data-copy]'), `${path}: copy stays`)
  }
  const peeked = await m51Mount('/resources/articles', { schema, api })
  await peeked.click(peeked.$('tbody tr [data-peek]'))
  await m32Until(() => peeked.$('[data-peek-sheet] ext-show'))
  assert.equal(peeked.$('[data-peek-sheet] ext-show').closest('a')?.getAttribute('href'), 'https://carrier.example.com/t/1')

  const labelled = await m51Mount('/resources/articles', { schema: m51Schema({ summary: { link: true, hints: { link_label: 'Track' } } }), api })
  assert.equal(shown(labelled).length, 0, 'the label\'s text instead of the element')
  assert.deepEqual(labelled.$$('tbody a').filter((anchor) => anchor.textContent.startsWith('Track')).length, 2)

  // A cut URL link reads as its text, with the whole value as its title, as without the element.
  const long = 'https://carrier.example.com/track/0123456789'
  const site = (display) => m51Schema({ fields: [field('site', { type: ['string', 'null'] }, { show_in_list: true, link: true, panel: 'Main', display: { type: 'url' }, hints: { truncate: 12 }, ...(display ? { display_element: { tag: TAG } } : {}) })] })
  const siteApi = (method, path, body) => {
    const reply = m51Api({ rows: () => ROWS.map((row) => ({ ...row, site: long })) })(method, path, body)
    if (shellRead(method, path) || method !== 'GET' || !path.startsWith('/resources/articles') || isCount(path) || /options/.test(path)) return reply
    return { body: { ...reply.body, links: { 1: { site: { href: long, external: true, spa: null } } } } }
  }
  const titles = []
  for (const display of [true, false]) {
    const cut = await m51Mount('/resources/articles', { schema: site(display), api: siteApi, columns: ['site'] })
    const anchor = cut.$$('tbody a').find((candidate) => candidate.getAttribute('href') === long)
    assert.ok(anchor, `a link (display element: ${display})`)
    titles.push([anchor.textContent.length < long.length, anchor.getAttribute('title')])
  }
  assert.deepEqual(titles, [[true, long], [true, long]], 'cut, with the whole URL as its title, with and without the element')
})

test('without a link a click on the element opens the row as text does; placeholders, frozen rows and trashed rows', async () => {
  const app = await m51Mount('/resources/articles')
  await app.click(shown(app, 'tbody')[0])
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1', 'a row click')
  assert.equal(app.$$('tbody input[type=checkbox]:checked').length, 0, 'nothing selected')

  let delay = 300
  const slow = (method, path) => {
    const reply = m51Api({ rows: () => many(30) })(method, path)
    if (shellRead(method, path) || isCount(path)) return reply
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return { body: listBody(many(30).slice((page - 1) * 25, page * 25), { page, total: 30 }), delay }
  }
  const loading = await mount('/resources/articles', m51Schema(), slow, { bootstrap: m32Boot([TAG]), before: (window) => m32Define(window, TAG, SHOWN), settle: 0 })
  await sleep(100)
  assert.equal(loading.$$('tbody ext-show').length, 0, 'placeholder rows mount nothing')
  assert.ok(loading.$('tbody .skeleton'), 'they show skeletons')
  await m32Until(() => shown(loading, 'tbody').length === 25)
  const old = shown(loading, 'tbody')
  loading.$('button[aria-label="Next page"]').click()
  await sleep(100)
  assert.ok(old.every((element) => element.isConnected), 'frozen rows keep their elements')
  assert.ok(old[0].closest('tbody').inert || old[0].closest('tbody').hasAttribute('inert'), 'inert')
  await m32Until(() => shown(loading, 'tbody').length === 5)
  assert.ok(old.every((element) => !element.isConnected), 'until the new rows swap in')
  delay = 0

  const trashed = await m51Mount('/resources/articles?trashed=only', { schema: withTrash(m51Schema()), api: m51Api({ rows: () => many(2) }) })
  assert.equal(shown(trashed, 'tbody').length, 2, 'trashed rows render it')
})

/** The focusable nodes of a row, as tag names with their labels. */
const stops = (row) => [...row.querySelectorAll('a[href], button, input, select, textarea, [tabindex]')].filter((node) => node.getAttribute('tabindex') !== '-1').map((node) => `${node.tagName}:${node.getAttribute('aria-label') ?? node.textContent.trim()}`)

test('the runtime title: a readable title lets the key mount its element; an unreadable one keeps the key\'s native link', async () => {
  const keyed = (readable, display = true) => {
    const schema = m51Schema()
    const articles = schema.resources[0]
    const id = articles.fields.find((candidate) => candidate['x-admin'].name === 'id')
    if (display) id['x-admin'].display_element = { tag: TAG }
    if (!readable) {
      articles.fields = articles.fields.filter((candidate) => candidate['x-admin'].name !== 'title')
      articles.title_field = null
    }
    return schema
  }
  const rows = (readable) => () => ROWS.map(({ title, ...row }) => (readable ? { title, ...row } : row))
  const reader = await m51Mount('/resources/articles', { schema: keyed(true), api: m51Api({ rows: rows(true) }), columns: ['id'] })
  assert.ok(shown(reader, 'tbody').some((element) => contextOf(element).field === 'id'), 'the key column mounts it')

  const blind = await m51Mount('/resources/articles', { schema: keyed(false), api: m51Api({ rows: rows(false) }), columns: ['id'] })
  assert.ok(!shown(blind, 'tbody').some((element) => contextOf(element).field === 'id'), 'no display mount on the key')
  const link = blind.$('tbody tr a[href="/admin/resources/articles/records/1"]')
  assert.equal(link?.textContent, '1', 'the native record link')
  const withStops = stops(blind.$('tbody tr'))
  const plain = await m51Mount('/resources/articles', { schema: keyed(false, false), api: m51Api({ rows: rows(false) }), columns: ['id'] })
  assert.deepEqual(withStops, stops(plain.$('tbody tr')), 'the same focusable nodes')
})

const fifty = () => many(50).map((row) => ({ ...row, code: 'A' }))
/** A 50-row list page: the stats and the requests (`/schema` aside). */
async function listCost(schema, { hooks, tags = [TAG], columns } = {}) {
  const app = await mount('/resources/articles?per_page=50', schema, m51Api({ rows: fifty }), {
    bootstrap: m32Boot(tags),
    before: (window) => {
      if (columns) window.localStorage.setItem('backroom:columns:user:1:articles', JSON.stringify({ on: columns, off: [] }))
      for (const tag of tags) m32Define(window, tag, SHOWN, hooks)
    },
  })
  await m32Until(() => app.$$('tbody tr').length === 50)
  await sleep(50)
  return { app, stats: extensions(app).stats(), requests: app.calls.filter((call) => call.path !== '/schema').map((call) => `${call.method} ${call.path}`) }
}

test('a 50-row list allocates no host or lifetime, one subscription and one theme observer; requests are equal', async () => {
  const counts = ({ hosts, lifetimes, mounts, subscriptions, themeObservers }) => [hosts, lifetimes, mounts, subscriptions, themeObservers]
  const none = m51Schema()
  none.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'summary')['x-admin'].display_element = undefined
  const elsewhere = await listCost(none)
  assert.deepEqual(counts(elsewhere.stats), [0, 0, 0, 0, 0], 'declared on another resource only')
  const plain = await listCost(m51Schema({ summary: { display_element: undefined } }), { tags: [] })
  assert.deepEqual(counts(plain.stats), [0, 0, 0, 0, 0], 'no display element anywhere')
  const one = await listCost(m51Schema())
  assert.deepEqual(counts(one.stats), [0, 0, 50, 1, 1], 'one display column')
  const two = await listCost(m51Schema({ fields: [field('code', { type: ['string', 'null'] }, { show_in_list: true, display_element: { tag: 'ext-two' } })] }), { tags: [TAG, 'ext-two'], columns: ['code'] })
  assert.deepEqual(counts(two.stats), [0, 0, 100, 1, 1], 'two display columns')
  let broken
  await quietly('error', async () => {
    broken = await listCost(m51Schema(), { hooks: { construct() { throw new Error('broken') } } })
  })
  assert.deepEqual(counts(broken.stats), [0, 0, 0, 1, 0], 'a broken tag')
  assert.deepEqual(one.requests, elsewhere.requests, 'the same requests, URLs included')

  // The mount cost, for the build notes: the median of five renders of the page, with and without.
  const median = (values) => values.sort((a, b) => a - b)[2]
  const timed = async (app) => {
    const times = []
    for (let run = 0; run < 5; run++) {
      popTo(app, '/')
      await m32Until(() => app.$$('tbody tr').length === 0)
      const start = performance.now()
      popTo(app, '/resources/articles?per_page=50')
      await m32Until(() => app.$$('tbody tr').length === 50 && !app.$('tbody .skeleton'), 5000)
      times.push(performance.now() - start)
    }
    return median(times)
  }
  const without = await timed((await listCost(none)).app)
  const withIt = await timed((await listCost(m51Schema())).app)
  console.log(`mount cost: 50 rows without ${without.toFixed(1)} ms, with ${withIt.toFixed(1)} ms`)
})

test('a related tab of eight rows and a latest panel add one subscription each, not one per row', async () => {
  const eight = Array.from({ length: 8 }, (_, index) => ({ id: index + 1, text: `c${index + 1}`, article_id: 1, mood: 'calm' }))
  const subscriptions = async (path, display, ready) => {
    const app = await m51Mount(path, { schema: m51Schema({ mood: display ? {} : { display_element: undefined } }), api: m51Api({ comments: () => eight }) })
    await m32Until(() => ready(app))
    await sleep(50)
    return extensions(app).stats().subscriptions
  }
  const tab = '/resources/articles/records/1?tab=related.comments.article_id'
  const tabWithout = await subscriptions(tab, false, (app) => app.$$('main tbody tr').length >= 8)
  const tabWith = await subscriptions(tab, true, (app) => shown(app, 'main tbody').length === 8)
  assert.equal(tabWith - tabWithout, 1, `the related table adds one (${tabWithout} → ${tabWith})`)
  const record = '/resources/articles/records/1'
  const latestWithout = await subscriptions(record, false, (app) => app.$('[data-latest] tbody tr'))
  const latestWith = await subscriptions(record, true, (app) => app.$('[data-latest] ext-show'))
  assert.equal(latestWith - latestWithout, 1, `the latest panel adds one (${latestWithout} → ${latestWith})`)
})

test('one theme observer serves a field seam and the display elements, and stops with the last of them', async () => {
  const schema = m51Schema({ fields: [field('code', { type: ['string', 'null'] }, { show_in_list: true, display_element: { tag: TAG } })] })
  const app = await m51Mount('/resources/articles', { schema, api: m51Api({ rows: () => [{ ...ROWS[0], code: 'A' }] }), extra: ['ext-seam'] })
  const window = app.dom.window
  m32Define(window, 'ext-seam', ['context', 'host'])
  const box = window.document.createElement('div')
  window.document.body.append(box)
  const seam = extensions(app).render(box, { tag: 'ext-seam', props: {}, context: {}, fallback: null })
  await m32Until(() => box.querySelector('ext-seam'))
  const elements = shown(app, 'tbody')
  assert.equal(elements.length, 2)
  assert.equal(extensions(app).stats().themeObservers, 1)
  const html = window.document.documentElement
  html.classList.add('dark')
  await sleep(30)
  assert.ok(elements.every((element) => element.isConnected && element.values.context.theme === 'dark'), 'updated without a remount')
  assert.equal(box.querySelector('ext-seam').values.context.theme, 'dark', 'the seam element too')
  await app.click(app.button('Columns'))
  await app.click(app.$('[data-columns-menu] input[aria-label="code"]'))
  assert.equal(shown(app, 'tbody').length, 1)
  assert.equal(extensions(app).stats().themeObservers, 1)
  html.classList.remove('dark')
  await sleep(30)
  assert.equal(shown(app, 'tbody')[0].values.context.theme, 'light')
  assert.equal(box.querySelector('ext-seam').values.context.theme, 'light')
  seam.unmount()
  assert.equal(extensions(app).stats().themeObservers, 1, 'the display elements still listen after the seam left')
  html.classList.add('dark')
  await sleep(30)
  assert.equal(shown(app, 'tbody')[0].values.context.theme, 'dark', 'and still follow the theme')
  html.classList.remove('dark')
  await sleep(30)
  await app.click(app.$('[data-columns-menu] input[aria-label="summary"]'))
  assert.equal(extensions(app).stats().themeObservers, 0, 'the last one left')
  await app.click(app.$('[data-columns-menu] input[aria-label="summary"]'))
  assert.equal(extensions(app).stats().themeObservers, 1)
  html.classList.add('dark')
  await sleep(30)
  assert.equal(shown(app, 'tbody')[0].values.context.theme, 'dark')
})

test('kit and raw display elements get the page nonce; kit cells of one tag share their style and sit inline-block', async () => {
  const schema = m51Schema({ fields: [field('code', { type: ['string', 'null'] }, { show_in_list: true, display_element: { tag: 'ext-raw' } })] })
  const before = (window) => {
    const script = window.document.createElement('script')
    script.setAttribute('nonce', 'n0nce')
    window.document.head.append(script)
    m32Define(window, 'ext-raw', SHOWN)
  }
  const app = await m51Mount('/resources/articles', { schema, api: m51Api({ rows: () => many(2).map((row) => ({ ...row, code: 'A' })) }), define: false, extra: ['ext-raw'], columns: ['code'], before })
  await withKit(app, (kit) => kit.defineDisplay(TAG, { styles: 'b{}', render() {} }))
  await m32Until(() => shown(app, 'tbody').length === 2)
  assert.equal(app.$('tbody ext-raw').values.host.nonce, 'n0nce', 'a raw element is given the nonce')
  const [a, b] = shown(app, 'tbody')
  assert.equal(a.host.nonce, 'n0nce')
  // jsdom has no adoptable sheets, so the kit inserts its style, under the nonce.
  const style = a.shadowRoot.querySelector('style')
  assert.equal(style.nonce || style.getAttribute('nonce'), 'n0nce', 'a kit element inserts its style with the nonce')
  // jsdom computes no :host rule: the base rule stands for the computed display.
  assert.match(style.textContent, /^:host\{display:inline-block;max-width:100%;vertical-align:middle\}/)
  assert.ok(b.shadowRoot.querySelector('style').textContent === style.textContent)
})

/** Orders-like articles: `status` a labelled badge and `total` a summed decimal, both drawn by `ext-show`; grouped by status. */
function nativeSchema() {
  const schema = m51Schema({
    fields: [field('total', { type: 'string', format: 'decimal' }, { show_in_list: true, kind: 'decimal', summary: 'sum', display_element: { tag: TAG } })],
  })
  const articles = schema.resources[0]
  const status = articles.fields.find((candidate) => candidate['x-admin'].name === 'status')
  Object.assign(status, { enum: undefined, oneOf: [{ const: 'draft', title: 'Draft' }, { const: 'shipped', title: 'Shipped' }] })
  Object.assign(status['x-admin'], { filterable: true, display: { type: 'badge', tones: [['shipped', 'positive']] }, display_element: { tag: TAG } })
  articles.group_by = [{ field: 'status', units: [] }]
  return schema
}
const nativeRows = () => ROWS.map((row) => ({ ...row, total: '2.50' }))

test('group headers, summary footers, the record header\'s badge, the edit form, the preview and the conflict dialog stay native', async () => {
  const groups = { by: 'status', unit: null, descending: false, items: [{ key: 'draft', from: 0, len: 1, count: 1, summaries: { total: { op: 'sum', value: '2.50' } } }, { key: 'shipped', from: 1, len: 1, count: 1 }] }
  const api = (method, path, body) => {
    if (isCount(path)) return { body: { total: 2, exact: true, summaries: { total: { op: 'sum', value: '5.00' } } } }
    if (method === 'GET' && /^\/resources\/articles(\?|$)/.test(path)) return { body: listBody(nativeRows(), { labels: LABELS, groups }) }
    if (method === 'PATCH' && path.endsWith('/dry-run')) return { body: { status: 'dry_run', op: 'update', changes: [{ field: 'status', before: 'draft', after: 'shipped' }, { field: 'total', before: '2.50', after: '3.00' }], changes_hidden: 0, confirmation: false } }
    return m51Api({ rows: nativeRows })(method, path, body)
  }
  const list = await m51Mount('/resources/articles?group_by=status', { schema: nativeSchema(), api, columns: ['total'] })
  await m32Until(() => list.$('main tfoot [data-summary=total]'))
  assert.ok(shown(list, 'main tbody[data-swap] > tr:not([data-group])').length >= 2, 'the cells mount it')
  assert.equal(list.$$('main tbody[data-swap] > tr[data-group] ext-show').length, 0, 'not the group headers')
  assert.match(list.$$('main tbody[data-swap] > tr[data-group]')[0].textContent, /Draft/)
  assert.equal(list.$$('main tfoot ext-show').length, 0, 'not the summary footer')

  const page = await m51Mount('/resources/articles/records/1', { schema: nativeSchema(), api })
  const header = page.$('[data-record-header]')
  assert.match(header.textContent, /draft/i, 'the header shows the status')
  assert.equal(header.querySelectorAll(TAG).length, 0, 'as its native badge')
  assert.ok(page.$$('main dd ext-show').some((element) => contextOf(element).field === 'status'), 'the field itself mounts it')

  const edit = await m51Mount('/resources/articles/records/1/edit', { schema: nativeSchema(), api })
  assert.ok(group(edit, 'status').querySelector('select, input, button'), 'the editor')
  assert.equal(group(edit, 'status').querySelectorAll(TAG).length + group(edit, 'total').querySelectorAll(TAG).length, 0)
  await edit.type(edit.fieldInput('title'), 'Changed')
  await edit.click(edit.$('form button[data-submit=preview]'))
  const dialog = edit.$$('[role=dialog]').at(-1)
  assert.match(dialog.querySelector('[data-change=status]').textContent, /draft.*→.*shipped/i)
  assert.equal(dialog.querySelectorAll(TAG).length, 0, 'the preview compares native values')

  // The conflict dialog compares native values too.
  let saves = 0
  const latest = () => nativeRows().map((row) => (row.id === 1 ? { ...row, status: 'shipped', total: '9.00' } : row))
  const conflicting = (method, path, body) => {
    if (method === 'PATCH' && !path.endsWith('/dry-run')) return saves++ === 0 ? { status: 409, body: { error: { code: 'record_changed', message: 'This record changed since you read it.' } } } : undefined
    if (method === 'GET' && path.startsWith('/resources/articles/records/1') && saves > 0) return { body: record(latest()[0], { labels: LABELS, version: 'v2' }) }
    return api(method, path, body)
  }
  const stale = await m51Mount('/resources/articles/records/1/edit', { schema: nativeSchema(), api: conflicting })
  await stale.type(stale.fieldInput('title'), 'Mine')
  await stale.submit()
  await m32Until(() => /Theirs/.test(stale.$$('[role=dialog]').at(-1)?.textContent ?? ''))
  const conflict = stale.$$('[role=dialog]').at(-1)
  assert.match(conflict.textContent, /Theirs: shipped/i)
  assert.equal(conflict.querySelectorAll(TAG).length, 0, 'the conflict dialog compares native values')
})

test('only the six placements draw display elements (pivots, inline rows, approvals and conflicts never do)', () => {
  const files = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? files(`${dir}/${entry.name}`) : /\.tsx?$/.test(entry.name) ? [`${dir}/${entry.name}`] : []))
  const root = new URL('../../src', import.meta.url).pathname
  const users = files(root).filter((file) => !file.endsWith('/extensions/display.tsx') && /\b(useDisplays|displayBody|DisplayValue)\(/.test(readFileSync(file, 'utf8'))).map((file) => file.slice(root.length + 1)).sort()
  assert.deepEqual(users, ['components/RecordPeek.tsx', 'components/RelatedTab.tsx', 'forms/SchemaForm.tsx', 'pages/ResourceIndex.tsx', 'pages/ResourceRecord.tsx'])
})

test('a row\'s focusable nodes are the same with the element; Tab wraps in the peek as without it', async () => {
  const live = await m51Mount('/resources/articles')
  const withStops = live.$$('tbody tr').map(stops)
  assert.ok(shown(live, 'tbody').every((element) => !element.hasAttribute('tabindex') && element.tabIndex < 0), 'no tab stop on the element')
  await live.click(live.$('tbody tr [data-peek]'))
  await m32Until(() => live.$('[data-peek-sheet] ext-show'))
  const { tabStops, trapTarget } = live.dom.window.__backroomFocus
  const sheet = live.$$('[role=dialog]').at(-1)
  const peekStops = tabStops(sheet)
  assert.ok(peekStops.every((node) => !node.closest(TAG)), 'Tab never lands inside it')
  assert.ok(trapTarget(sheet, peekStops.at(-1), false) === peekStops[0], 'Tab wraps from the last stop')
  assert.ok(trapTarget(sheet, peekStops[0], true) === peekStops.at(-1), 'Shift+Tab wraps from the first')
  const peekNames = peekStops.map((node) => `${node.tagName}:${node.getAttribute('aria-label') ?? node.textContent.trim()}`)

  const native = await mount('/resources/articles', m51Schema(), m51Api(), { bootstrap: m32Boot([]) })
  assert.deepEqual(withStops, native.$$('tbody tr').map(stops), 'the same stops as the native value')
  await native.click(native.$('tbody tr [data-peek]'))
  await m32Until(() => native.$('[data-peek-sheet]'))
  const nativeSheet = native.$$('[role=dialog]').at(-1)
  assert.deepEqual(native.dom.window.__backroomFocus.tabStops(nativeSheet).map((node) => `${node.tagName}:${node.getAttribute('aria-label') ?? node.textContent.trim()}`), peekNames)
})

test('a record modal (which has no aside) mounts no display element, and its first field gets the focus', async () => {
  const prefs = field('prefs', { type: ['object', 'null'], default: { lines: 2 } }, { writable: false, panel: 'Side', display_element: { tag: TAG } })
  const schema = withDashboard(m51Schema({ fields: [prefs] }), [widgetSlot('w', 'value', { element: 'ext-host' })])
  const app = await mount('/', schema, (method, path, body) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(1)) } } : m51Api()(method, path, body)), {
    bootstrap: m32Boot([TAG, 'ext-host']),
    before: (window) => { m32Define(window, 'ext-host', M32_WIDGET_PROPS); m32Define(window, TAG, SHOWN) },
  })
  await m32Until(() => app.$('ext-host'))
  app.$('ext-host').values.host.openRecordModal({ mode: 'create', resource: 'articles' })
  await m32Until(() => app.$('[role=dialog] form'))
  await sleep(100)
  const dialog = app.$$('[role=dialog]').at(-1)
  assert.equal(dialog.querySelectorAll(TAG).length, 0, 'nothing to draw: the modal lays out no aside')
  const title = [...dialog.querySelectorAll('input')].find((input) => input.closest('[data-field]')?.dataset.field === 'title')
  assert.ok(title && app.dom.window.document.activeElement === title, 'the first field has the focus')
})

test('A read-only session: an extension\'s create dialog shows its form read-only with Create off; a session that may write fills it in', async () => {
  for (const readOnly of [true, false]) {
    const schema = withDashboard(m51Schema(), [widgetSlot('w', 'value', { element: 'ext-host' })])
    Object.assign(schema.actor, { impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: readOnly, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } })
    const app = await mount('/', schema, (method, path, body) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(1)) } } : m51Api()(method, path, body)), {
      bootstrap: m32Boot(['ext-host']),
      before: (window) => m32Define(window, 'ext-host', M32_WIDGET_PROPS),
    })
    await m32Until(() => app.$('ext-host'))
    app.$('ext-host').values.host.openRecordModal({ mode: 'create', resource: 'articles' })
    await m32Until(() => app.$('[role=dialog] form'))
    await sleep(100)
    const dialog = app.$$('[role=dialog]').at(-1)
    const title = [...dialog.querySelectorAll('input')].find((input) => input.closest('[data-field]')?.dataset.field === 'title')
    assert.equal(title.readOnly, readOnly, `read-only session: ${readOnly}`)
    assert.equal(title.disabled, false)
    const create = dialog.querySelector('button[type=submit]')
    assert.equal(create.disabled, readOnly)
    assert.equal(Boolean(dialog.querySelector('[data-read-only-reason]')), readOnly)
  }
})

/** A `ResizeObserver` whose boxes are `rem` wide (at 16 px). */
const roomOf = (rem) => class {
  constructor(callback) { this.callback = callback }
  observe(target) {
    const width = rem * 16
    const box = { inlineSize: width, blockSize: 200 }
    this.callback([{ target, contentRect: { width, height: 200, top: 0, left: 0, right: width, bottom: 200, x: 0, y: 0 }, borderBoxSize: [box], contentBoxSize: [box] }], this)
  }
  unobserve() {}
  disconnect() {}
}

test('a display column keeps its min_width when the table must scroll; without one it sizes as its native type; phone cards', async () => {
  const choices = ['a', 'b', 'c', 'd'].map((name) => field(`choice_${name}`, { type: 'string', enum: ['one', 'two'] }, { show_in_list: true }))
  const schemaWith = (display) => {
    const schema = m51Schema({ fields: choices })
    const status = schema.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'status')
    status['x-admin'].display = { type: 'badge', tones: [] }
    if (display) status['x-admin'].display_element = display
    return schema
  }
  const rows = () => ROWS.map((row) => ({ ...row, choice_a: 'one', choice_b: 'one', choice_c: 'one', choice_d: 'two' }))
  const columns = ['id', 'status', 'parent_id', 'summary', 'choice_a', 'choice_b', 'choice_c', 'choice_d']
  // `wide`: the table's card measures that many rem, so the room past the minimums is shared out.
  const widthOf = async (display, wide = 0) => {
    const before = (window) => {
      window.ResizeObserver = roomOf(34)
      if (wide) Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get() { return this.classList?.contains('overflow-x-auto') ? wide * 16 : 0 } })
    }
    const app = await m51Mount('/resources/articles', { schema: schemaWith(display), api: m51Api({ rows }), columns, before })
    const names = app.$$('thead th').map((th) => th.textContent.trim())
    const cols = app.$$('main table colgroup col')
    const index = names.indexOf('status')
    return { app, width: Number.parseFloat(cols[index].style.width), table: Number.parseFloat(app.$('main table').style.minWidth) }
  }
  const declared = await widthOf({ tag: TAG, min_width: 11 })
  assert.ok(declared.table > 34, `the minimums exceed the room (${declared.table} rem)`)
  assert.ok(declared.width >= 11, `the status column keeps 11 rem (${declared.width})`)
  assert.ok(declared.app.$('main table').closest('.overflow-x-auto'), 'the table scrolls inside its card')
  const plain = await widthOf({ tag: TAG })
  const native = await widthOf(null)
  assert.equal(plain.width, native.width, 'without min_width, the native badge\'s width')
  // In a wide room the spare width goes by `grow`: none at 0, a title's share at 5.
  const still = await widthOf({ tag: TAG, min_width: 6, grow: 0 }, 200)
  const grows = await widthOf({ tag: TAG, min_width: 6, grow: 5 }, 200)
  assert.equal(still.width, 6, `grow 0 keeps the minimum (${still.width})`)
  assert.ok(grows.width > still.width + 4, `grow 5 takes the room (${grows.width} rem)`)

  // Below `sm`: a carded display column shows the element after its label; one past the top three isn't carded.
  const cardApp = (await widthOf({ tag: TAG, min_width: 11 })).app
  const cells = (name) => cardApp.$$('tbody tr')[0].querySelectorAll(`td[data-label="${name}"]`)[0]
  const status = cells('status')
  assert.match(status.className, /max-sm:block/, 'the badge-priority display column is carded')
  assert.ok(status.querySelector(TAG), 'with the element after its label')
  const summary = cells('summary')
  assert.match(summary.className, /max-sm:hidden/, 'a display column below the top three isn\'t carded')
})

test('on the previous kit the demo module links, its other elements define, and the two display tags stay undefined', async () => {
  // A child process: the kit's URL resolves once per process, so the previous kit gets its own.
  const script = testUrl('../test-dist/previous-demo.mjs')
  writeFileSync(script, `
    import { registerHooks } from 'node:module'
    import { JSDOM } from 'jsdom'
    const previous = ${JSON.stringify(testUrl('fixtures/kit/v1-previous/kit.js').href)}
    registerHooks({ resolve: (specifier, context, next) => (specifier === '/vendor/backroom/kit/v1/kit.js' ? { url: previous, shortCircuit: true } : next(specifier, context)) })
    const { window } = new JSDOM('<!doctype html><html><body></body></html>', { url: 'http://localhost/admin', pretendToBeVisual: true })
    for (const name of ['document', 'navigator', 'HTMLElement', 'Element', 'customElements', 'CustomEvent', 'Event', 'Node', 'ShadowRoot', 'MutationObserver', 'getComputedStyle', 'AbortController', 'AbortSignal', 'CSSStyleSheet', 'requestAnimationFrame', 'cancelAnimationFrame', 'sessionStorage', 'localStorage']) {
      if (window[name] !== undefined) Object.defineProperty(globalThis, name, { value: window[name], configurable: true, writable: true })
    }
    Object.defineProperty(globalThis, 'window', { value: window, configurable: true, writable: true })
    globalThis.CSS = { supports: () => false }
    let error = null
    try {
      await import(${JSON.stringify(testUrl('../../examples/demo-app/extensions/demo/demo.js').href)})
    } catch (thrown) {
      error = String(thrown)
    }
    const tags = ['demo-stock', 'demo-swatch', 'demo-image', 'demo-reason', 'demo-status-strip', 'demo-workbench', 'demo-shipment', 'demo-tracking']
    console.log(JSON.stringify({ error, defined: Object.fromEntries(tags.map((tag) => [tag, Boolean(window.customElements.get(tag))])) }))
  `)
  const child = spawnSync(process.execPath, [script.pathname], { encoding: 'utf8', cwd: testUrl('..').pathname })
  assert.equal(child.status, 0, child.stderr)
  const { error, defined } = JSON.parse(child.stdout.trim().split('\n').at(-1))
  assert.equal(error, null, 'the entry module imports')
  assert.deepEqual(defined, {
    'demo-stock': true, 'demo-swatch': true, 'demo-image': true, 'demo-reason': true, 'demo-status-strip': true, 'demo-workbench': true,
    'demo-shipment': false, 'demo-tracking': false,
  })

  // With the two tags declared but never defined, the list and the record show native values.
  const schema = m51Schema({ tag: 'demo-shipment' })
  const list = await mount('/resources/articles', schema, m51Api(), { bootstrap: m32Boot(['demo-shipment']) })
  assert.equal(list.$$('demo-shipment').length, 0)
  assert.equal(list.$$('tbody tr').filter((row) => /step/.test(row.textContent)).length, 2, 'native list cells')
  const page = await mount('/resources/articles/records/1', schema, m51Api(), { bootstrap: m32Boot(['demo-shipment']) })
  assert.equal(page.$$('demo-shipment').length, 0)
  assert.match(page.$('main').textContent, /step/, 'the native record value')
})
