// SPA tests: screens, the extension elements that draw a resource's list body, its record's
// Details tab, and its create and edit forms' main body.
import assert from 'node:assert/strict'
import { incidental, listBody, mount, NO_ACTORS, RECORD_ACTIONS, record, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, awaiting, completed, field, fine, fixture, hover, isRows, m17Choose, m17FileHints, m17Image, m17Widget, manifest, pendingApproval, relatedList, resourceEntry, until, withTrash, written, toastTexts } from './fixtures.mjs'

const BOARD = 'ext-board'
const SCREENS_URL = '/vendor/backroom/ext/main/ext/screens.js?id=s1'
const EAGER = { extensions: [{ id: 'ext', elements: [BOARD], stylesheets: [] }] }
const LAZY = { extensions: [{ id: 'ext', elements: [BOARD], stylesheets: [], lazy: [{ url: SCREENS_URL, elements: [BOARD] }] }] }
const BOARD_ENTRY = { tag: BOARD, label: 'Board', fields: ['title', 'status', 'author_id', 'summary', 'views'] }

const boardFields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
  field('title', { type: 'string' }, { show_in_list: true, searchable: true }),
  field('status', { type: 'string', enum: ['draft', 'review', 'published'] }, { show_in_list: true }),
  field('author_id', { type: ['integer', 'null'] }, { show_in_list: true, kind: 'relation', relation: { target_resource: 'articles', display_field: 'title' } }),
  field('summary', { type: ['string', 'null'] }),
  field('views', { type: 'integer' }, { show_in_list: true }),
  field('hidden_note', { type: ['string', 'null'] }, { show_in_list: true }),
]

/** The articles with a board, a Publish row action, and whatever `extra` changes on the resource. */
function boardSchema({ screens = { index: BOARD_ENTRY }, actions = [actionEntry()], extra = {}, actor } = {}) {
  const schema = manifest({ fields: boardFields(), actor })
  Object.assign(schema.resources[0], { title_field: 'title', actions, ...(screens ? { screens } : {}), ...extra })
  return schema
}

const rowsOf = () => [
  { id: 1, title: 'First', status: 'draft', author_id: 7, summary: 'One', views: 3, hidden_note: 'x' },
  { id: 2, title: 'Second', status: 'published', author_id: null, summary: null, views: 4, hidden_note: 'y' },
]

/** A list reply with the sidecars a board reads. */
const boardList = (rows = rowsOf(), extra = {}) => ({
  body: listBody(rows, {
    labels: { author_id: { 7: 'Ann' } },
    row_actions: Object.fromEntries(rows.map((row) => [String(row.id), { publish: row.status === 'published' ? 'Already published.' : null }])),
    versions: Object.fromEntries(rows.map((row) => [String(row.id), `v${row.id}`])),
    ...extra,
  }),
})

/** Defines the board: it keeps every `page` it is given and calls `ready()` when connected unless told not to. */
function defineBoard(window, tag = BOARD, { ready = true, connect, disconnect, setPage } = {}) {
  class Board extends window.HTMLElement {
    constructor() {
      super()
      this.pages = []
    }
    get page() { return this.pages.at(-1) }
    set page(value) {
      setPage?.(this, value)
      this.pages.push(value)
    }
    connectedCallback() {
      connect?.(this)
      if (ready) this.ready()
    }
    disconnectedCallback() { disconnect?.(this) }
  }
  window.customElements.define(tag, Board)
}

const listApi = (reply = () => boardList(), writes) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && isRows(path)) return reply(path)
  if (method !== 'GET') return writes?.(method, path, body) ?? { body: completed() }
  return incidental(method, path)
}

const openList = (path = '/resources/articles', { schema = boardSchema(), api = listApi(), boot = EAGER, define = true, hooks, before, settle } = {}) =>
  mount(path, schema, api, {
    bootstrap: boot,
    before: (window) => {
      if (define) defineBoard(window, BOARD, hooks)
      before?.(window)
    },
    settle,
  })

const board = (app) => app.$(BOARD)
const body = (app) => app.$('[data-screen="index"]')?.dataset.body ?? 'none'
const listCalls = (app) => app.calls.filter((call) => call.method === 'GET' && isRows(call.path)).map((call) => call.path)
const toggle = (app, label) => app.$$('[data-screen-toggle] [role=tab]').find((tab) => tab.textContent.trim() === label)
const tick = () => sleep(40)
/** What `promise` resolved to within `ms`, or `'pending'`: a move that should refuse at once fails its assertion instead of hanging. */
const settled = (promise, ms = 400) => Promise.race([promise, sleep(ms).then(() => 'pending')])
const fieldsOf = (path) => decodeURIComponent(new URL(`http://x${path}`).searchParams.get('fields') ?? '').split(',')

test('a plain list draws the board; a view keeps it; the trash and a grouping show the table, the grouped one with its way back', async () => {
  const app = await openList()
  assert.equal(body(app), 'custom')
  assert.ok(board(app), 'the board mounted')
  assert.ok(app.$('table') === null, 'no table under it')
  assert.equal(toggle(app, 'Board').getAttribute('aria-selected'), 'true')

  const searched = await openList('/resources/articles?q=First')
  assert.equal(body(searched), 'custom', 'a search keeps the board: it shows the same filtered page')

  const trash = await openList('/resources/articles?trashed=only', { schema: withTrash(boardSchema()) })
  assert.ok(board(trash) === null)
  assert.ok(trash.$('table'))
  assert.ok(trash.$('[data-screen-toggle]') === null, 'no toggle in the trash')

  const grouped = await openList('/resources/articles?group_by=status', { schema: boardSchema({ extra: { group_by: [{ field: 'status', units: [] }] } }) })
  assert.ok(board(grouped) === null)
  assert.ok(grouped.$('table'))
  assert.equal(toggle(grouped, 'Board').disabled, true, 'the board is off while grouped')
  assert.match(grouped.$('[data-screen-toggle]').textContent, /Board shows ungrouped rows/)
  await grouped.click(grouped.button('Clear grouping'))
  assert.equal(grouped.dom.window.location.search, '', 'the same list without the grouping')
  assert.equal(body(grouped), 'custom')
  assert.ok(board(grouped))
})

test('the toggle is there on a resource with no search, filters, views or grouping', async () => {
  const fields = boardFields().map((each) => ({ ...each, 'x-admin': { ...each['x-admin'], searchable: false, filterable: false, show_in_list: false, list_optional: false } }))
  // No action either: a bulk action would bring the toolbar for its bar.
  const schema = boardSchema({ actions: [] })
  schema.resources[0].fields = fields
  schema.resources[0].capabilities = { ...schema.resources[0].capabilities, searchable: false, filterable: false }
  const app = await openList('/resources/articles', { schema })
  assert.ok(app.$('[data-toolbar] [data-screen-toggle]'), 'the toolbar renders for the toggle alone')
  await app.click(toggle(app, 'Table'))
  assert.ok(board(app) === null)
  assert.ok(app.$('[data-screen-toggle]'), 'and stays to switch back')
})

test('one request: its fields are the columns and the board\'s, with versions; the table and the board read the same key; an unconfigured list asks as before', async () => {
  const app = await openList()
  const calls = listCalls(app)
  assert.equal(calls.length, 1, calls.join('\n'))
  const fields = fieldsOf(calls[0])
  assert.deepEqual(fields, ['title', 'status', 'author_id', 'views', 'hidden_note', 'summary', 'id'], 'listed columns, then the board\'s, then the key')
  assert.match(calls[0], /versions=1/)
  assert.match(calls[0], /with=row_actions/)
  // Switching to the table and back reads nothing.
  await app.click(toggle(app, 'Table'))
  assert.ok(app.$('table'))
  await app.click(toggle(app, 'Board'))
  assert.ok(board(app))
  assert.equal(listCalls(app).length, 1, 'the toggle sends no list request')

  const plain = await openList('/resources/articles', { schema: boardSchema({ screens: null }) })
  const [only] = listCalls(plain)
  assert.deepEqual(fieldsOf(only), ['title', 'status', 'author_id', 'views', 'hidden_note', 'id'])
  assert.doesNotMatch(only, /versions=1/, 'no version without a move')

  const noMoves = await openList('/resources/articles', { schema: boardSchema({ actions: [] }) })
  assert.doesNotMatch(listCalls(noMoves)[0], /versions=1/, 'a board on a resource without row actions reads no versions')
})

test('the deletion column outside the trash: the navigation and the page read one key (it read twice before)', async () => {
  const fields = [...boardFields(), field('deleted_at', { type: ['string', 'null'], format: 'date-time' }, { show_in_list: true, writable: false })]
  const schema = withTrash(boardSchema({ screens: null }))
  schema.resources[0].fields = fields
  schema.resources[0].soft_delete_field = 'deleted_at'
  const app = await openList('/', { schema })
  await app.click(app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles')))
  await until(() => app.$('table tbody tr'))
  assert.ok(app.$('table tbody tr'), 'the list drew')
  const calls = listCalls(app)
  assert.equal(new Set(calls).size, 1, calls.join('\n'))
  assert.ok(!fieldsOf(calls[0]).includes('deleted_at'))
})

test('a fallback (the deadline, a decline, a failed import) shows the table from the reply already held', async () => {
  const late = await openList('/resources/articles', { hooks: { ready: false }, before: (window) => { window.__backroomFormReadyMs = 600 } })
  assert.equal(body(late), 'pending')
  await sleep(700)
  assert.ok(board(late) === null)
  assert.ok(late.$('table tbody tr'), 'the table drew the held rows')
  assert.equal(listCalls(late).length, 1, 'nothing read again')

  const declined = await openList('/resources/articles', { hooks: { ready: false, connect: (el) => queueMicrotask(() => el.decline('no lanes')) } })
  assert.ok(declined.$('table tbody tr'))
  assert.equal(listCalls(declined).length, 1)

  const failed = await openList('/resources/articles', { boot: LAZY, define: false })
  failed.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new failed.dom.window.Event('error'))
  await sleep(80)
  assert.ok(failed.$('table tbody tr'))
  assert.equal(listCalls(failed).length, 1)
  assert.equal(toggle(failed, 'Board').disabled, true, 'a broken module turns the board off')
  assert.match(failed.$('[data-screen-toggle]').textContent, /Not available here/)
})

test('each row holds the board\'s fields only, labels as text, links and tone where present; an unchanged row keeps its object', async () => {
  // An external link to anything but a web address is left out, as the table leaves it out.
  const links = { 1: { title: { href: '/x', external: false, spa: '/resources/articles/records/1' }, summary: { href: 'https://one.example', external: true, spa: null } }, 2: { summary: { href: 'javascript:alert(1)', external: true, spa: null } } }
  let reply = boardList(rowsOf(), { links, tones: { 2: { tone: 'positive', label: 'Live' } } })
  const app = await openList('/resources/articles', { api: listApi(() => reply) })
  const page = board(app).page
  assert.ok(Object.isFrozen(page) && Object.isFrozen(page.rows) && Object.isFrozen(page.rows[0]) && Object.isFrozen(page.rows[0].values))
  assert.deepEqual(Object.keys(page), ['rows', 'state', 'error', 'count', 'page', 'hasMore', 'fields'])
  assert.deepEqual([page.state, page.error, page.count, page.page, page.hasMore], ['ready', null, 2, 1, false])
  assert.deepEqual([...page.fields], BOARD_ENTRY.fields)
  const [first, second] = page.rows
  assert.deepEqual({ ...first.values }, { title: 'First', status: 'draft', author_id: 7, summary: 'One', views: 3 }, 'no key, no hidden column')
  assert.deepEqual(first.labels, { author_id: { 7: 'Ann' } })
  assert.deepEqual(Object.keys(first), ['id', 'values', 'labels', 'moves', 'links'])
  assert.deepEqual(first.links.title.spa, '/resources/articles/records/1')
  assert.deepEqual(Object.keys(first.links), ['title', 'summary'])
  assert.equal('tone' in first, false)
  assert.deepEqual(second.tone, { tone: 'positive', label: 'Live' })
  assert.equal('links' in second, false, 'absent when empty: its only link isn\'t to a web address')
  assert.equal(first.id, '1')
  assert.ok(app.$('table') === null)
  // A refresh with the same rows keeps both objects; a new version on one row replaces it.
  reply = boardList(rowsOf(), { links, tones: { 2: { tone: 'positive', label: 'Live' } }, versions: { 1: 'v1', 2: 'v9' } })
  board(app).refresh()
  await sleep(200)
  const next = board(app).page
  assert.ok(next !== page, 'a new page')
  assert.ok(next.rows[0] === first, 'the unchanged row is the same object')
  assert.ok(next.rows[1] !== second, 'the row whose version changed is new')
})

test('an integer beyond 2^53 arrives exact; with no rows the board draws, not the empty state', async () => {
  const big = { body: '{"data":[{"id":1,"title":"A","status":"draft","author_id":null,"summary":null,"views":9007199254740993}],"page":1,"per_page":25,"total":1,"labels":{},"has_more":false,"has_more_exact":true,"total_exact":true,"row_actions":{"1":{"publish":null}},"versions":{"1":"v1"}}' }
  const app = await openList('/resources/articles', { api: listApi(() => big) })
  assert.equal(board(app).page.rows[0].values.views.digits, '9007199254740993')
  const empty = await openList('/resources/articles', { api: listApi(() => boardList([])) })
  assert.equal(empty.$('[data-screen="index"]').dataset.body, 'custom')
  assert.equal(board(empty).page.count, 0)
  assert.doesNotMatch(empty.$('main').textContent, /No articles yet/)
})

test('count is the page\'s; the pager stays and paging keeps the board', async () => {
  const many = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, title: `T${index + 1}`, status: 'draft', author_id: null, summary: null, views: 1 }))
  const app = await openList('/resources/articles', { api: listApi((path) => (/page=2/.test(path) ? boardList(many.slice(0, 3), { page: 2, has_more: false }) : boardList(many, { has_more: true }))) })
  assert.equal(board(app).page.count, 25)
  assert.equal(board(app).page.hasMore, true)
  assert.ok(app.$('[data-list-footer]'), 'the pager stays')
  await app.click(app.$$('[data-list-footer] button').find((button) => /next/i.test(button.getAttribute('aria-label') ?? button.textContent)))
  await until(() => board(app)?.page.page === 2)
  assert.equal(board(app).page.page, 2)
  assert.equal(board(app).page.count, 3)
  assert.equal(body(app), 'custom', 'the same mount')
})

/** Clicks the dialog's run button. */
const runDialog = async (app, label = 'Publish') => {
  const dialog = app.$('[role=dialog]')
  const button = [...dialog.querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === label && candidate.type === 'submit')
  button.click()
  await sleep(150)
}
const closeDialog = async (app) => {
  const dialog = app.$('[role=dialog]')
  const close = [...dialog.querySelectorAll('button')].find((candidate) => /^(Close|Cancel)$/.test(candidate.textContent.trim()) || candidate.getAttribute('aria-label') === 'Close')
  close.click()
  await sleep(150)
}

test('a move opens the native dialog naming the card, waits for the click, and sends the version it was drawn with', async () => {
  const app = await openList()
  const move = board(app).page.rows[0].moves[0]
  assert.deepEqual([move.action, move.label, move.refusal], ['publish', 'Publish', null])
  assert.equal(board(app).page.rows[1].moves[0].refusal, 'Already published.')
  const result = move.run()
  await sleep(150)
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog, 'the dialog opened')
  assert.match(dialog.textContent, /First/, 'it names the card')
  assert.equal(app.writes().length, 0, 'nothing runs before the click')
  await runDialog(app)
  const [sent] = app.writes()
  assert.equal(sent.path, '/resources/articles/actions/publish')
  assert.deepEqual(sent.body.target_ids, ['1'])
  assert.deepEqual(sent.body.expected_versions, { 1: 'v1' })
  const done = await result
  assert.equal(done.kind, 'done')
  assert.equal(done.outcome.status, 'completed')
  assert.equal('reveal' in done.outcome, false)
  await until(() => listCalls(app).length > 1)
  assert.ok(listCalls(app).length > 1, 'the write refetched the list')
})

test('a one-click action\'s move still opens its dialog and waits for the click', async () => {
  // A read-only action with no input runs as its dialog opens anywhere else; a move never does.
  const schema = boardSchema({ actions: [actionEntry({ side_effect: 'read_only' })] })
  const app = await openList('/resources/articles', { schema })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(250)
  assert.ok(app.$('[role=dialog]'), 'the dialog opened')
  assert.equal(app.writes().length, 0, 'nothing ran before the click')
  await runDialog(app)
  assert.equal(app.writes().length, 1)
  assert.deepEqual(app.writes()[0].body.expected_versions, { 1: 'v1' })
  assert.equal((await result).kind, 'done')
})

test('a stale dry run and a stale run resolve stale and read the list again at once', async () => {
  const schema = boardSchema({ actions: [actionEntry({ preview: true })] })
  const stale = { status: 409, body: { error: { code: 'stale_context', message: 'The record changed.' } } }
  const app = await openList('/resources/articles', { schema, api: listApi(() => boardList(), () => stale) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(250)
  const dry = app.writes().find((call) => call.path.endsWith('/dry-run'))
  assert.ok(dry, 'the preview ran')
  assert.deepEqual(dry.body.expected_versions, { 1: 'v1' }, 'the dry run carries the version')
  await until(() => listCalls(app).length === 2)
  assert.equal(listCalls(app).length, 2, 'the list was read again at once')
  await closeDialog(app)
  assert.deepEqual(await settled(result, 1000), { kind: 'refused', code: 'stale' })

  const run = await openList('/resources/articles', { api: listApi(() => boardList(), () => stale) })
  const second = board(run).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(run)
  await closeDialog(run)
  assert.deepEqual(await settled(second, 1000), { kind: 'refused', code: 'stale' })
})

test('a failed run resolves failed with its message and reads the list on close; closing untouched is cancelled', async () => {
  const app = await openList('/resources/articles', { api: listApi(() => boardList(), () => ({ status: 500, body: { error: { code: 'internal', message: 'Boom.' } } })) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  const before = listCalls(app).length
  await closeDialog(app)
  const failed = await result
  assert.equal(failed.kind, 'failed')
  assert.equal(failed.code, 'failed')
  assert.match(failed.message, /Boom/)
  await until(() => listCalls(app).length > before)
  assert.ok(listCalls(app).length > before, 'read again on close: the write may have landed')

  const cancelled = await openList()
  const next = board(cancelled).page.rows[0].moves[0].run()
  await sleep(150)
  await closeDialog(cancelled)
  assert.deepEqual(await next, { kind: 'cancelled' })
})

test('a run that succeeds after a failed one reads the list once, not again on close', async () => {
  let runs = 0
  const flaky = (method, path) => (path.endsWith('/dry-run') || runs++ > 0 ? undefined : { status: 500, body: { error: { code: 'internal', message: 'Boom.' } } })
  const app = await openList('/resources/articles', { api: listApi(() => boardList(), flaky) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  const before = listCalls(app).length
  await runDialog(app)
  assert.equal((await settled(result)).kind, 'done')
  assert.equal(listCalls(app).length, before + 1, 'the success reads again')
  assert.ok(app.$('[role=dialog]') === null, 'nothing left to read in it')
  await sleep(150)
  assert.equal(listCalls(app).length, before + 1, 'closing reads nothing more')
})

test('a failed run whose dialog the manifest ends reads nothing on its way out', async () => {
  // Another row action stays, so the list's query doesn't change and reads nothing itself.
  const feature = actionEntry({ name: 'feature', label: 'Feature' })
  let schema = boardSchema({ actions: [actionEntry(), feature] })
  const app = await openList('/resources/articles', { schema: () => schema, api: listApi(() => boardList(), () => ({ status: 500, body: { error: { code: 'internal', message: 'Boom.' } } })) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  const before = listCalls(app).length
  schema = boardSchema({ actions: [feature] })
  app.dom.window.__backroomCache.revoke('item:unrelated')
  assert.deepEqual(await settled(result, 1000), { kind: 'refused', code: 'unavailable' })
  await sleep(150)
  assert.equal(listCalls(app).length, before, 'no read from the dialog\'s end')
})

test('refusals before any request: read-only, refused, no version, another dialog open, a page that moved on', async () => {
  const readOnly = await openList('/resources/articles', { schema: boardSchema({ actor: { impersonation: { read_only: true, expires_at: '2099-01-01T00:00:00Z' } } }) })
  assert.deepEqual(await settled(board(readOnly).page.rows[0].moves[0].run()), { kind: 'refused', code: 'read_only' })
  assert.ok(readOnly.$('[role=dialog]') === null)

  const app = await openList()
  const [first, second] = board(app).page.rows
  assert.deepEqual(await settled(second.moves[0].run()), { kind: 'refused', code: 'unavailable' }, 'refused by the server')
  const open = first.moves[0].run()
  await sleep(100)
  assert.deepEqual(await settled(first.moves[0].run()), { kind: 'refused', code: 'busy' }, 'one dialog at a time')
  await closeDialog(app)
  assert.deepEqual(await open, { kind: 'cancelled' })
  assert.equal(app.writes().length, 0)

  const noVersion = await openList('/resources/articles', { api: listApi(() => boardList(rowsOf(), { versions: null })) })
  assert.deepEqual(await settled(board(noVersion).page.rows[0].moves[0].run()), { kind: 'refused', code: 'unavailable' })
})

test('a move kept from another query or an older version is stale without a request; a query change ends its open dialog stale', async () => {
  let version = 'v1'
  const app = await openList('/resources/articles', { api: listApi(() => boardList(rowsOf(), { versions: { 1: version, 2: 'v2' } })) })
  const kept = board(app).page.rows[0].moves[0]
  const open = kept.run()
  await sleep(100)
  // The filters change: the same row at the same version in the next query.
  app.dom.window.history.pushState({}, '', '/admin/resources/articles?q=F')
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(250)
  assert.deepEqual(await settled(open, 1000), { kind: 'refused', code: 'stale' }, 'its dialog ended')
  assert.ok(app.$('[role=dialog]') === null)
  assert.deepEqual(await settled(kept.run()), { kind: 'refused', code: 'stale' }, 'the earlier query\'s move')
  const current = board(app).page.rows[0].moves[0]
  assert.ok(current !== kept)
  // A refresh with a new version makes the drawn move stale.
  version = 'v5'
  board(app).refresh()
  await sleep(200)
  assert.deepEqual(await settled(current.run()), { kind: 'refused', code: 'stale' })
  assert.equal(app.writes().length, 0)
})

test('while the next query loads, the rows stay the previous query\'s; after it lands the same row is a new object and the kept move is stale', async () => {
  const api = listApi((path) => (path.includes('q=F') ? { ...boardList(), delay: 400 } : boardList()))
  const app = await openList('/resources/articles', { api })
  const before = board(app).page.rows[0]
  app.dom.window.history.pushState({}, '', '/admin/resources/articles?q=F')
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(120)
  const during = board(app).page
  assert.equal(during.state, 'stale')
  assert.ok(during.rows[0] === before, 'the previous query\'s row, as it was')
  const taken = during.rows[0].moves[0]
  await sleep(500)
  const after = board(app).page
  assert.equal(after.state, 'ready')
  assert.ok(after.rows[0] !== before, 'the same id and version in the next query is a new row')
  assert.deepEqual(await settled(taken.run()), { kind: 'refused', code: 'stale' })
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
})

/** Moves the list to `path` as the browser's back and forward do. */
const visit = async (app, path, ms = 150) => {
  app.dom.window.history.pushState({}, '', `/admin${path}`)
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(ms)
}

test('back to an earlier query after the next one landed, a move kept from the first visit is stale and the rows are new', async () => {
  const app = await openList('/resources/articles', { api: listApi(() => boardList()) })
  const before = board(app).page.rows[0]
  const kept = before.moves[0]
  await visit(app, '/resources/articles?q=F')
  assert.equal(board(app).page.state, 'ready')
  await visit(app, '/resources/articles')
  assert.equal(board(app).page.state, 'ready')
  assert.ok(board(app).page.rows[0] !== before, 'the same query string, a new visit: new rows')
  assert.deepEqual(await settled(kept.run()), { kind: 'refused', code: 'stale' })
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
})

test('back to an earlier query before the next one landed, a move kept from the first visit is stale and the rows are new', async () => {
  const app = await openList('/resources/articles', { api: listApi((path) => (path.includes('q=F') ? { ...boardList(), delay: 600 } : boardList())) })
  const before = board(app).page.rows[0]
  const kept = before.moves[0]
  await visit(app, '/resources/articles?q=F', 100)
  assert.equal(board(app).page.state, 'stale', 'the next query is still loading')
  await visit(app, '/resources/articles')
  assert.equal(board(app).page.state, 'ready')
  assert.ok(board(app).page.rows[0] !== before, 'new rows for the new visit')
  assert.deepEqual(await settled(kept.run()), { kind: 'refused', code: 'stale' })
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
  await sleep(600)
})

test('rows read for a grouping or the trash never reach the board; it waits for its own read', async () => {
  const late = (marker) => listApi((path) => (path.includes(marker) ? boardList() : { ...boardList(), delay: 400 }))
  const grouped = await openList('/resources/articles?group_by=status', { schema: boardSchema({ extra: { group_by: [{ field: 'status', units: [] }] } }), api: late('group_by') })
  await grouped.click(grouped.button('Clear grouping'))
  await sleep(100)
  assert.ok(board(grouped), 'the board mounted at once')
  assert.deepEqual(board(grouped).pages.map((page) => [page.state, page.rows.length]), [['loading', 0]], 'no grouped rows')
  await sleep(500)
  assert.deepEqual([board(grouped).page.state, board(grouped).page.rows.length], ['ready', 2])

  const trash = await openList('/resources/articles?trashed=only', { schema: withTrash(boardSchema()), api: late('trashed') })
  assert.ok(board(trash) === null)
  trash.dom.window.history.pushState({}, '', '/admin/resources/articles')
  trash.dom.window.dispatchEvent(new trash.dom.window.PopStateEvent('popstate'))
  await sleep(100)
  assert.ok(board(trash), 'the board mounted at once')
  assert.deepEqual(board(trash).pages.map((page) => [page.state, page.rows.length]), [['loading', 0]], 'no deleted rows')
  await sleep(500)
  assert.deepEqual([board(trash).page.state, board(trash).page.rows.length], ['ready', 2])
})

test('a pending approval is done and the card stays', async () => {
  const gated = boardSchema({ actions: [actionEntry({ approval: { by: ['admin'], ttl_seconds: 3600 } })] })
  const app = await openList('/resources/articles', { schema: gated, api: listApi(() => boardList(), () => ({ status: 202, body: awaiting('ap-1') })) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app, 'Request approval')
  const done = await result
  assert.equal(done.kind, 'done')
  assert.equal(done.outcome.status, 'pending_approval')
  assert.equal(board(app).page.rows[0].values.status, 'draft')
})

test('a manifest reload that drops the action ends its open dialog unavailable', async () => {
  let schema = boardSchema()
  const app = await openList('/resources/articles', { schema: () => schema })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  assert.ok(app.$('[role=dialog]'))
  schema = boardSchema({ actions: [] })
  app.dom.window.__backroomCache.revoke('item:unrelated')
  assert.deepEqual(await settled(result, 1000), { kind: 'refused', code: 'unavailable' })
  assert.equal(app.writes().length, 0)
})

test('a revoked record leaves the next page, its kept move is stale without a request, and its open dialog ends stale', async () => {
  const app = await openList()
  const [first] = board(app).page.rows
  const open = first.moves[0].run()
  await sleep(150)
  app.dom.window.__backroomCache.revoke('record:articles:1', { revalidate: false })
  assert.deepEqual(await settled(open, 1000), { kind: 'refused', code: 'stale' })
  await until(() => board(app).page.rows.every((row) => row.id !== '1'))
  assert.deepEqual(board(app).page.rows.map((row) => row.id), ['2'])
  assert.deepEqual(await settled(first.moves[0].run()), { kind: 'refused', code: 'stale' })
  assert.equal(app.writes().length, 0)
})

test('a record put back after its revocation shows again with the next list read; its moves drawn before stay stale, even once a record read clears the revocation', async () => {
  const lists = listApi()
  const api = (method, path, body) => (method === 'GET' && path === '/resources/articles/records/1' ? { body: record(rowsOf()[0], { version: 'v1' }) } : lists(method, path, body))
  const app = await openList('/resources/articles', { api })
  const cache = app.dom.window.__backroomCache
  const [first] = board(app).page.rows
  // The table's trash, then its undo: the record is revoked, and back on the server.
  cache.revoke('record:articles:1', { revalidate: false })
  await until(() => board(app).page.rows.every((row) => row.id !== '1'))
  board(app).refresh()
  await until(() => board(app).page.rows.some((row) => row.id === '1'))
  assert.deepEqual(board(app).page.rows.map((row) => row.id), ['1', '2'], 'a list read since the revocation shows the row again')
  const back = board(app).page.rows[0]
  assert.ok(back !== first, 'a new row, with its own moves')
  assert.ok(cache.isRevoked('record:articles:1'), 'a list reply never clears the revocation for the rest of the app')
  assert.deepEqual(await settled(first.moves[0].run()), { kind: 'refused', code: 'stale' }, 'a move drawn before the revocation')
  const open = back.moves[0].run()
  await sleep(150)
  assert.ok(app.$('[role=dialog]'), 'the restored row\'s move opens its dialog')
  await closeDialog(app)
  assert.equal((await settled(open, 1000)).kind, 'cancelled')
  // A record read makes the record visible again everywhere: the old move is still stale.
  await cache.load(['record', 'articles', '1', ''], '/resources/articles/records/1')
  assert.equal(cache.isRevoked('record:articles:1'), false, 'the record read cleared the revocation')
  assert.deepEqual(await settled(first.moves[0].run()), { kind: 'refused', code: 'stale' }, 'still stale after the record read')
  assert.ok(app.$('[role=dialog]') === null, 'no dialog')
  assert.equal(app.writes().length, 0)
})

test('a list read that started before the revocation keeps the row hidden when it lands late, even after a record read cleared the revocation', async () => {
  let delay = 0
  const lists = listApi(() => ({ ...boardList(), delay }))
  const api = (method, path, body) => (method === 'GET' && path === '/resources/articles/records/1' ? { body: record(rowsOf()[0], { version: 'v1' }) } : lists(method, path, body))
  const app = await openList('/resources/articles', { api })
  const cache = app.dom.window.__backroomCache
  delay = 400
  const before = listCalls(app).length
  board(app).refresh()
  await until(() => listCalls(app).length > before)
  // The read is on its way; the record is revoked, then a record read makes it visible again.
  cache.revoke('record:articles:1', { revalidate: false })
  await cache.load(['record', 'articles', '1', ''], '/resources/articles/records/1')
  assert.equal(cache.isRevoked('record:articles:1'), false)
  await sleep(500)
  assert.deepEqual(board(app).page.rows.map((row) => row.id), ['2'], 'the late reply began before the revocation')
  delay = 0
  board(app).refresh()
  await until(() => board(app).page.rows.length === 2)
  assert.deepEqual(board(app).page.rows.map((row) => row.id), ['1', '2'], 'a read begun since shows it')
})

test('a revoked record ends its move\'s dialog even after the move resolved done, secret and all', async () => {
  const schema = boardSchema({ actions: [actionEntry({ reveals: true })] })
  const reveal = { body: completed({ message: 'Rotated.', reveal: { label: 'Key', value: 'sk-SECRET-57' } }) }
  const app = await openList('/resources/articles', { schema, api: listApi(() => boardList(), () => reveal) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  assert.equal((await settled(result)).kind, 'done')
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /sk-SECRET-57/, 'the dialog shows the secret')
  app.dom.window.__backroomCache.revoke('record:articles:1', { revalidate: false })
  await sleep(150)
  assert.ok(app.$('[role=dialog]') === null, 'the dialog is gone')
  assert.doesNotMatch(app.$('body').textContent, /sk-SECRET-57/)
})

test('a move that takes its record out of reach is done, not stale, and its toast shows', async () => {
  let ran = false
  let app = null
  const publish = () => {
    ran = true
    // Read again after the write, the record is no longer this person's to see.
    setTimeout(() => app.dom.window.__backroomCache.revoke('record:articles:1', { revalidate: false }), 60)
    return { body: completed({ message: 'Published.' }) }
  }
  app = await openList('/resources/articles', { api: listApi(() => (ran ? { ...boardList(), delay: 400 } : boardList()), publish) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  assert.equal((await settled(result, 1000)).kind, 'done')
  assert.ok(toastTexts(app).some((text) => /Published\./.test(text)))
})

test('a dialog closed while its run is in flight resolves as the run ends, and a failed one reads the list again', async () => {
  const failing = { status: 500, body: { error: { code: 'internal', message: 'Boom.' } }, delay: 300 }
  const app = await openList('/resources/articles', { api: listApi(() => boardList(), () => failing) })
  const result = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  const dialog = app.$('[role=dialog]')
  ;[...dialog.querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === 'Publish' && candidate.type === 'submit').click()
  await sleep(30)
  const before = listCalls(app).length
  await closeDialog(app)
  assert.ok(app.$('[role=dialog]') === null, 'closed')
  assert.equal(await settled(result, 50), 'pending', 'the run is still in flight')
  const failed = await settled(result, 1000)
  assert.equal(failed.kind, 'failed')
  assert.match(failed.message, /Boom/)
  assert.ok(!toastTexts(app).some((text) => /Boom/.test(text)), 'the screen says it, not the panel too')
  await until(() => listCalls(app).length > before)
  assert.ok(listCalls(app).length > before, 'read again: the write may have landed')

  const succeeding = await openList('/resources/articles', { api: listApi(() => boardList(), () => ({ body: completed(), delay: 300 })) })
  const done = board(succeeding).page.rows[0].moves[0].run()
  await sleep(150)
  ;[...succeeding.$('[role=dialog]').querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === 'Publish' && candidate.type === 'submit').click()
  await sleep(30)
  await closeDialog(succeeding)
  assert.equal((await settled(done, 1000)).kind, 'done')
})

test('a second run of the same action doesn\'t take over the result of a first one whose dialog closed in flight', async () => {
  let runs = 0
  const writes = () => (++runs === 1 ? { status: 500, body: { error: { code: 'internal', message: 'Boom.' } }, delay: 500 } : { body: completed(), delay: 50 })
  const app = await openList('/resources/articles', { api: listApi(() => boardList(), writes) })
  const first = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  await closeDialog(app)
  assert.equal(await settled(first, 20), 'pending', 'the first run is in flight')
  const second = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  assert.equal((await settled(second, 1000)).kind, 'done', 'the second run')
  const failed = await settled(first, 1500)
  assert.equal(failed.kind, 'failed', 'the first run\'s own end')
  assert.match(failed.message, /Boom/)
})

test('a closed dialog\'s late reply shows no secret over another dialog\'s, and a move that ended stale doesn\'t follow its visit', async () => {
  const schema = boardSchema({ actions: [actionEntry({ reveals: true }), actionEntry({ name: 'rotate', label: 'Rotate', reveals: true })] })
  const offered = { row_actions: { 1: { publish: null, rotate: null }, 2: { publish: null, rotate: null } } }
  const writes = (method, path) =>
    path.endsWith('/publish')
      ? { body: completed({ reveal: { label: 'Key', value: 'sk-FIRST-57' } }), delay: 500 }
      : { body: completed({ reveal: { label: 'Key', value: 'sk-SECOND-57' } }) }
  const app = await openList('/resources/articles', { schema, api: listApi(() => boardList(rowsOf(), offered), writes) })
  const first = board(app).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(app)
  await closeDialog(app)
  const second = board(app).page.rows[0].moves[1].run()
  await sleep(150)
  await runDialog(app, 'Rotate')
  assert.equal((await settled(second, 1000)).kind, 'done')
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /sk-SECOND-57/, 'the second dialog shows its secret')
  assert.equal((await settled(first, 1000)).kind, 'done', 'the first run ended')
  await sleep(50)
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /sk-SECOND-57/, 'still the second secret')
  assert.doesNotMatch(app.$('body').textContent, /sk-FIRST-57/, 'the closed dialog\'s secret shows nowhere')

  const visiting = await openList('/resources/articles', { api: listApi(() => boardList(), () => ({ body: completed({ message: 'Moved on.', visit: { resource: 'articles', id: '2' } }), delay: 400 })) })
  const move = board(visiting).page.rows[0].moves[0].run()
  await sleep(150)
  await runDialog(visiting)
  visiting.dom.window.history.pushState({}, '', '/admin/resources/articles?q=F')
  visiting.dom.window.dispatchEvent(new visiting.dom.window.PopStateEvent('popstate'))
  assert.deepEqual(await settled(move, 1000), { kind: 'refused', code: 'stale' }, 'the query change ended the move')
  await sleep(500)
  assert.equal(visiting.dom.window.location.pathname, '/admin/resources/articles', 'the late visit moved no page')
  assert.doesNotMatch(visiting.$('body').textContent, /Moved on\./, 'and toasted nothing')
})

test('a retired board reads nothing: its kept refresh after the table or a new identity, and a late 409 from a move that ended stale', async () => {
  const app = await openList()
  const refresh = board(app).refresh
  await app.click(toggle(app, 'Table'))
  assert.ok(board(app) === null, 'the table shows')
  const shown = listCalls(app).length
  refresh()
  await sleep(150)
  assert.equal(listCalls(app).length, shown, 'the table\'s list isn\'t read again by the board it replaced')

  const other = await openList()
  const old = board(other)
  const kept = old.refresh
  other.dom.window.__backroomCache.setRevision('"other"')
  await until(() => board(other) && board(other) !== old)
  await sleep(150)
  const after = listCalls(other).length
  kept()
  await sleep(150)
  assert.equal(listCalls(other).length, after, 'the earlier identity\'s board reads nothing')

  // A dry run that answers 409 after the query moved on: the move ended stale, and its late reply
  // doesn't read the next query again.
  const schema = boardSchema({ actions: [actionEntry({ preview: true })] })
  const stale = { status: 409, body: { error: { code: 'stale_context', message: 'The record changed.' } }, delay: 300 }
  const late = await openList('/resources/articles', { schema, api: listApi(() => boardList(), () => stale) })
  const result = board(late).page.rows[0].moves[0].run()
  await sleep(100)
  assert.ok(late.writes().some((call) => call.path.endsWith('/dry-run')), 'the dry run is in flight')
  late.dom.window.history.pushState({}, '', '/admin/resources/articles?q=F')
  late.dom.window.dispatchEvent(new late.dom.window.PopStateEvent('popstate'))
  assert.deepEqual(await settled(result, 1000), { kind: 'refused', code: 'stale' })
  await sleep(100)
  const moved = listCalls(late).length
  await sleep(400)
  assert.equal(listCalls(late).length, moved, 'the late 409 read nothing')
})

test('a retired detail screen\'s kept refresh reads nothing after the standard page took over', async () => {
  const app = await openRecord()
  const refresh = review(app).refresh
  const standard = app.$$('[data-screen-toggle] [role=tab]').find((tab) => tab.textContent.trim() !== 'Review')
  await app.click(standard)
  assert.ok(review(app) === null, 'the standard page shows')
  const reads = recordReads(app)
  refresh()
  await sleep(150)
  assert.equal(recordReads(app), reads)
})

test('a screen whose connection throws after ready() reads nothing as it is detached', async () => {
  // The board connects once, then fails when it comes back after the table.
  let connections = 0
  const app = await openList('/resources/articles', { hooks: {
    ready: false,
    connect: (el) => {
      el.ready()
      if (++connections === 1) return
      el.failing = true
      throw new Error('no connection')
    },
    disconnect: (el) => el.failing && el.refresh(),
  } })
  await app.click(toggle(app, 'Table'))
  const shown = listCalls(app).length
  await app.click(toggle(app, 'Board'))
  await sleep(150)
  assert.equal(connections, 2, 'the board connected again')
  assert.equal(body(app), 'native', 'the table took over')
  assert.equal(listCalls(app).length, shown, 'the failed board read nothing')

  const record = await openRecord(RECORD_PATH, { define: false, before: (window) => {
    window.customElements.define(REVIEW, class extends window.HTMLElement {
      connectedCallback() {
        this.ready()
        throw new Error('no connection')
      }
      disconnectedCallback() { this.refresh() }
    })
  } })
  await sleep(150)
  assert.equal(detailBody(record), 'native', 'the standard page took over')
  assert.equal(recordReads(record), 1, 'the failed detail screen read nothing')
})

test('keys from inside the board\'s shadow root are the board\'s, and typing in any editable region never fires the list\'s shortcuts', async () => {
  const schema = boardSchema()
  Object.assign(schema.resources[0].fields.find((one) => one['x-admin'].name === 'status')['x-admin'], { filterable: true, kind: 'enum' })
  const app = await openList('/resources/articles', { schema, hooks: { connect: (el) => {
    const root = el.shadowRoot ?? el.attachShadow({ mode: 'open' })
    root.innerHTML = '<input id="note"><div id="card" tabindex="0"></div><div id="rich" contenteditable></div><div id="plain" contenteditable="plaintext-only"></div><div id="tile" tabindex="0"></div>'
    root.getElementById('card').addEventListener('keydown', (event) => event.preventDefault())
  } } })
  const root = board(app).shadowRoot
  const press = (target, key) => target.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key, bubbles: true, composed: true, cancelable: true }))
  const path = () => app.dom.window.location.pathname
  const input = root.getElementById('note')
  input.focus()
  press(input, 'c')
  press(input, '/')
  await sleep(100)
  assert.equal(path(), '/admin/resources/articles', 'no create page')
  assert.ok(root.activeElement === input, 'focus stayed in the board\'s input')
  press(root.getElementById('card'), 'c')
  await sleep(100)
  assert.equal(path(), '/admin/resources/articles', 'a key the board handled is its own')
  const menus = () => app.$$('[role=dialog], [role=menu], [role=listbox]').length
  press(input, 'f')
  await sleep(100)
  assert.equal(menus(), 0, 'no filter menu from the board\'s input')
  press(root.getElementById('rich'), 'f')
  press(root.getElementById('plain'), 'c')
  press(root.getElementById('tile'), 'c')
  await sleep(100)
  assert.equal(menus(), 0, 'no filter menu from the board\'s editable region')
  assert.equal(path(), '/admin/resources/articles', 'the board owns every key from inside it, editable or not')
  // Editable regions of the page itself, in both forms.
  const doc = app.dom.window.document
  const region = (value) => {
    const div = doc.createElement('div')
    div.setAttribute('contenteditable', value)
    doc.body.append(div)
    return div
  }
  press(region('plaintext-only'), 'c')
  press(region(''), 'f')
  await sleep(100)
  assert.equal(path(), '/admin/resources/articles', 'no create page from a plaintext-only region')
  assert.equal(menus(), 0, 'no filter menu from a contenteditable region')
  press(app.dom.window.document.body, 'f')
  await sleep(100)
  assert.ok(menus() > 0, 'the filter shortcut works outside the board')
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(100)
  // Outside the board the shortcut still works.
  press(app.dom.window.document.body, 'c')
  await sleep(150)
  assert.equal(path(), '/admin/resources/articles/new')
})

test('a new data generation remounts the board and the old moves answer stale', async () => {
  const app = await openList()
  const old = board(app)
  const move = old.page.rows[0].moves[0]
  app.dom.window.__backroomCache.setRevision('"other"')
  await until(() => board(app) && board(app) !== old)
  assert.ok(board(app) !== old, 'a new element')
  assert.equal(old.isConnected, false)
  assert.deepEqual(await settled(move.run()), { kind: 'refused', code: 'stale' })
  assert.equal(app.writes().length, 0)
})

test('pending until ready, then custom; the toggle shows at once; a definition after a fallback changes nothing; the table choice is remembered, a fallback isn\'t', async () => {
  const app = await openList('/resources/articles', { boot: LAZY, define: false, settle: 0 })
  await until(() => app.$(`script[src="${SCREENS_URL}"]`))
  assert.equal(body(app), 'pending')
  assert.ok(app.$('[data-screen-toggle]'), 'the toggle shows at once')
  assert.ok(app.$(`script[src="${SCREENS_URL}"]`), 'the navigation asked for the module')
  defineBoard(app.dom.window)
  app.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new app.dom.window.Event('load'))
  await until(() => body(app) === 'custom')
  assert.equal(body(app), 'custom', 'cold: custom once defined and ready')

  // A warm module (already defined): custom with no script request.
  const warm = await openList()
  assert.equal(body(warm), 'custom')
  assert.equal(warm.$$('script[src]').length, 0)

  // The deadline, then a late definition: the table stays.
  const late = await openList('/resources/articles', { boot: LAZY, define: false, before: (window) => { window.__backroomFormReadyMs = 120 } })
  await sleep(250)
  assert.ok(late.$('table'))
  defineBoard(late.dom.window)
  late.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new late.dom.window.Event('load'))
  await sleep(150)
  assert.ok(board(late) === null, 'a late definition replaces nothing')
  assert.equal(late.dom.window.sessionStorage.length, 0, 'an automatic fallback isn\'t remembered')

  // The person's choice is remembered for the tab, per actor and resource.
  const chosen = await openList()
  await chosen.click(toggle(chosen, 'Table'))
  assert.ok(board(chosen) === null)
  const keys = Object.keys(chosen.dom.window.sessionStorage)
  assert.equal(keys.length, 1)
  assert.match(keys[0], /screen:user:1:articles:index$/)
  const again = await openList('/resources/articles', { boot: LAZY, define: false, before: (window) => window.sessionStorage.setItem(keys[0], 'standard') })
  assert.ok(again.$('table'), 'reloaded on the table')
  assert.equal(again.$$('script[src]').length, 0, 'no module for a table chosen before')
  const other = await openList('/resources/articles', { schema: boardSchema({ actor: { id: 'user:2' } }), before: (window) => window.sessionStorage.setItem(keys[0], 'standard') })
  assert.equal(body(other), 'custom', 'another person\'s choice is theirs')
})

test('a module that breaks after the person chose the table turns the board option off at once', async () => {
  const app = await openList('/resources/articles', { boot: LAZY, define: false })
  await until(() => app.$(`script[src="${SCREENS_URL}"]`))
  await app.click(toggle(app, 'Table'))
  assert.ok(board(app) === null)
  assert.equal(toggle(app, 'Board').disabled, false)
  app.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new app.dom.window.Event('error'))
  await sleep(80)
  assert.equal(toggle(app, 'Board').disabled, true, 'nothing else re-rendered the toggle')
  assert.match(app.$('[data-screen-toggle]').textContent, /Not available here/)
})

test('another person under the same list reads their own remembered choice', async () => {
  let schema = boardSchema()
  const app = await openList('/resources/articles', { schema: () => schema })
  await app.click(toggle(app, 'Table'))
  const [key] = Object.keys(app.dom.window.sessionStorage)
  await app.click(toggle(app, 'Board'))
  assert.equal(body(app), 'custom')
  app.dom.window.sessionStorage.setItem(key.replace('user:1', 'user:2'), 'standard')
  schema = boardSchema({ actor: { id: 'user:2' } })
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await until(() => board(app) === null)
  assert.ok(app.$('table'), 'user 2 chose the table')
  schema = boardSchema()
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await until(() => board(app) !== null)
  assert.equal(body(app), 'custom', 'user 1 is back on the board')
})

test('a page setter that throws gives way to the table; the body reads pending, custom, then native', async () => {
  const thrower = await openList('/resources/articles', { hooks: { ready: false, setPage: () => { throw new Error('bad page') } } })
  await sleep(80)
  assert.equal(body(thrower), 'native')
  assert.ok(board(thrower) === null)
  assert.ok(thrower.$('table tbody tr'), 'the held rows')
  assert.equal(listCalls(thrower).length, 1)

  const seen = []
  const app = await openList('/resources/articles', { hooks: { ready: false, connect: (el) => { seen.push(el.closest('[data-screen]')?.dataset.body); setTimeout(() => { el.ready(); setTimeout(() => el.decline('changed its mind'), 30) }, 30) } } , settle: 0 })
  await until(() => body(app) === 'custom')
  seen.push(body(app))
  await until(() => body(app) === 'native')
  seen.push(body(app))
  assert.deepEqual(seen.slice(-3), ['pending', 'custom', 'native'])
  assert.ok(app.$('table tbody tr'))
})

test('a hover reads the list but loads no module; storage that throws keeps the choice for the mount', async () => {
  const schema = boardSchema()
  const app = await mount('/', schema, listApi(), { bootstrap: LAZY, before: fine })
  const link = app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Articles'))
  await hover(app, link, 150)
  assert.ok(app.calls.some((call) => call.method === 'GET' && isRows(call.path)), 'the hover read the list')
  assert.equal(app.$$('script[src]').length, 0, 'no module on hover')

  const blocked = await openList('/resources/articles', {
    before: (window) => {
      // Storage that refuses this module's keys, as a locked-down browser does.
      for (const method of ['getItem', 'setItem']) {
        const original = window.Storage.prototype[method]
        window.Storage.prototype[method] = function (key, ...rest) {
          if (String(key).includes('screen:')) throw new Error('blocked')
          return original.call(this, key, ...rest)
        }
      }
    },
  })
  assert.equal(body(blocked), 'custom')
  await blocked.click(toggle(blocked, 'Table'))
  assert.ok(blocked.$('table'), 'the choice holds without storage')
})

test('a failed read gives no rows, a normalized error and the alert above the board', async () => {
  let fail = false
  const app = await openList('/resources/articles', { api: listApi(() => (fail ? { status: 500, body: { error: { code: 'internal', message: 'Down.' } } } : boardList())) })
  fail = true
  board(app).refresh()
  await until(() => board(app).page.state === 'error')
  const page = board(app).page
  assert.deepEqual([page.state, page.rows.length, page.error.code, page.error.message], ['error', 0, 'internal', 'Down.'])
  assert.ok(app.$('[role=alert]') || app.$('main').textContent.includes('Down.'), 'the alert shows')
})

test('no selection, bulk bar or Columns menu with the board; the search, pager and toggle stay', async () => {
  const app = await openList()
  assert.ok(app.$('input[type=checkbox]') === null, 'no selection')
  assert.ok(app.$$('button').find((button) => /Columns/.test(button.textContent)) === undefined, 'no Columns menu')
  assert.ok(app.$('input[aria-label="Search"]'), 'the search stays')
  assert.ok(app.$('[data-list-footer]'), 'the pager stays')
})

// ── Detail ───────────────────────────────────────────────────────────────────────────────────────

const REVIEW = 'ext-review'
const REVIEW_BOOT = { extensions: [{ id: 'ext', elements: [REVIEW], stylesheets: [] }] }
const REVIEW_LAZY = { extensions: [{ id: 'ext', elements: [REVIEW], stylesheets: [], lazy: [{ url: SCREENS_URL, elements: [REVIEW] }] }] }
const RECORD_PATH = '/resources/articles/records/1'
const LATEST_LIST = relatedList({ key: 'latest.articles.author_id', kind: 'latest', resource: 'articles', field: 'author_id', label: 'Latest by author', columns: null, query_template: 'filter[author_id][eq]={key}&sort=-id&per_page=1' })
const RELATED_LIST = relatedList({ key: 'related.articles.author_id', resource: 'articles', field: 'author_id', label: 'By author' })
const draftOnly = { op: 'eq', col: 'status', val: 'draft' }

const reviewFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }, { searchable: true }),
  field('status', { type: 'string', enum: ['draft', 'published'] }),
  field('author_id', { type: ['integer', 'null'] }, { kind: 'relation', relation: { target_resource: 'articles', display_field: 'title' } }),
  field('body', { type: ['string', 'null'] }, { hide_on_detail: true }),
  field('secret', { type: ['string', 'null'] }, { write_only: true }),
  field('note', { type: ['string', 'null'] }, { visible_when: draftOnly }),
  field('cover', { type: ['object', 'null'] }, { ...m17FileHints, show_in_list: false }),
  field('attachment', { type: ['object', 'null'] }, { ...m17FileHints, show_in_list: false }),
  field('missing', { type: ['string', 'null'] }),
]

/** Articles with a review screen, a record widget, a latest panel, a related tab, and three detail actions. */
function reviewSchema({ screens = { detail: { tag: REVIEW, label: 'Review' } }, actor } = {}) {
  const schema = manifest({ fields: reviewFields(), actor })
  Object.assign(schema.resources[0], {
    title_field: 'title',
    actions: [actionEntry(), actionEntry({ name: 'feature', label: 'Feature', hide_when_refused: true }), actionEntry({ name: 'archive', label: 'Archive' })],
    record_widgets: [{ id: 'sales', title: 'Sales', shape: 'value', span: 2, rows: 1, poll: null, ranges: ['7d', '30d'], range: '7d' }],
    related: [LATEST_LIST, RELATED_LIST],
    ...(screens ? { screens } : {}),
  })
  return schema
}

const reviewData = (extra = {}) => ({ id: 1, title: 'First', status: 'draft', author_id: 7, body: 'Hidden', note: 'Draft note', cover: m17Image, attachment: null, ...extra })
const reviewRecord = (extra = {}, data = {}) =>
  record(reviewData(data), {
    labels: { author_id: { 7: 'Ann' } },
    links: { 1: { title: { href: '/x', external: false, spa: '/resources/articles/records/2' }, note: { href: 'javascript:alert(1)', external: true, spa: null } } },
    actions: { publish: null, feature: 'Not featured here.', archive: 'Locked.' },
    pending: { data: [pendingApproval], actors: NO_ACTORS },
    ...extra,
  })

/** The record API: the record (`reply()` decides it), its widget, and the author's articles. */
const recordApi = (reply = () => ({ body: reviewRecord() }), writes) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && path.startsWith(`${RECORD_PATH}/widgets/sales`)) return { body: m17Widget() }
  // The harness answers the plain record path (it strips `?with=pending`).
  if (method === 'GET' && (path === RECORD_PATH || path.startsWith(`${RECORD_PATH}?`))) return reply(path)
  if (method === 'GET' && isRows(path)) return { body: listBody([]) }
  if (method !== 'GET') return writes?.(method, path, body) ?? { body: completed() }
  return incidental(method, path)
}

/** Defines the review element: it keeps every `detail` it is given and calls `ready()` when connected. */
function defineReview(window, { ready = true } = {}) {
  class Review extends window.HTMLElement {
    constructor() {
      super()
      this.details = []
    }
    get detail() { return this.details.at(-1) }
    set detail(value) { this.details.push(value) }
    connectedCallback() { if (ready) this.ready() }
  }
  window.customElements.define(REVIEW, Review)
}

const openRecord = (path = RECORD_PATH, { schema = reviewSchema(), api = recordApi(), boot = REVIEW_BOOT, define = true, before } = {}) =>
  mount(path, schema, api, {
    bootstrap: boot,
    before: (window) => {
      if (define) defineReview(window)
      before?.(window)
    },
  })

const review = (app) => app.$(REVIEW)
const detailBody = (app) => app.$('[data-screen="detail"]')?.dataset.body ?? 'none'
const reads = (app, prefix) => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith(prefix)).length
const recordReads = (app) => reads(app, `${RECORD_PATH}?`)
const sideReads = (app) => reads(app, `${RECORD_PATH}/widgets/`) + app.calls.filter((call) => call.method === 'GET' && /filter%5Bauthor_id%5D|filter\[author_id\]/.test(call.path)).length

test('the screen replaces the widgets, the fields and the latest panels as a unit; the standard page reads them', async () => {
  const app = await openRecord()
  assert.equal(detailBody(app), 'custom')
  assert.ok(review(app))
  assert.equal(sideReads(app), 0, 'no widget or latest panel read while the screen shows')
  assert.ok(app.$('[data-slot="sales"]') === null)
  assert.ok(app.$('[data-screen-toggle]'), 'the toggle at the top of Details')
  assert.ok(app.$$('button').some((button) => button.getAttribute('aria-label') === 'More'), 'the header keeps its actions menu')
  assert.ok(app.$('[role=tablist]'), 'the tabs stay')

  await app.click(toggle(app, 'Standard'))
  await until(() => sideReads(app) >= 2)
  assert.equal(review(app), null)
  assert.equal(detailBody(app), 'native')
  assert.ok(app.$('[data-slot="sales"]'), 'the widget strip')
  assert.ok(sideReads(app) >= 2, 'the widget and the latest panel read')
  assert.match(app.$('main').textContent, /Draft note/, 'the field panels')
})

test('a module that breaks after the person chose the standard page turns the screen option off at once', async () => {
  const app = await openRecord(RECORD_PATH, { boot: REVIEW_LAZY, define: false })
  await until(() => app.$(`script[src="${SCREENS_URL}"]`))
  await app.click(toggle(app, 'Standard'))
  assert.equal(detailBody(app), 'native')
  assert.equal(toggle(app, 'Review').disabled, false)
  app.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new app.dom.window.Event('error'))
  await sleep(80)
  assert.equal(toggle(app, 'Review').disabled, true, 'nothing else re-rendered the toggle')
  assert.match(app.$('[data-screen-toggle]').textContent, /Not available here/)
})

test('another tab, the trash and their preloads stay standard and request no module', async () => {
  const tabbed = await openRecord(`${RECORD_PATH}?tab=related.articles.author_id`, { boot: REVIEW_LAZY, define: false })
  assert.equal(review(tabbed), null)
  assert.equal(tabbed.$$('script[src]').length, 0, 'no module for a related tab')
  const activity = await openRecord(`${RECORD_PATH}?tab=activity`, { boot: REVIEW_LAZY, define: false })
  assert.equal(activity.$$('script[src]').length, 0)

  const trashed = await openRecord(`${RECORD_PATH}?trashed=1`, { schema: withTrash(reviewSchema()), api: recordApi(() => ({ body: reviewRecord({ trashed: true }, { deleted_at: '2026-12-01T00:00:00Z' }) })), boot: REVIEW_LAZY, define: false })
  assert.equal(review(trashed), null)
  assert.ok(trashed.$('[data-screen-toggle]') === null)
  assert.equal(trashed.$$('script[src]').length, 0, 'no module from the trash')

  // A navigation to Details asks for it beside the record read.
  const app = await mount('/', reviewSchema(), recordApi(), { bootstrap: REVIEW_LAZY })
  app.dom.window.history.pushState({}, '', `/admin${RECORD_PATH}`)
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await until(() => app.$(`script[src="${SCREENS_URL}"]`))
  assert.ok(app.$(`script[src="${SCREENS_URL}"]`))
  defineReview(app.dom.window)
  app.$(`script[src="${SCREENS_URL}"]`).dispatchEvent(new app.dom.window.Event('load'))
  await until(() => detailBody(app) === 'custom')
  assert.equal(detailBody(app), 'custom')
})

test('values follow what the standard page shows; labels, links, inline rows, truncation, the pending count and the actions', async () => {
  const app = await openRecord()
  const { detail } = review(app)
  assert.ok(Object.isFrozen(detail) && Object.isFrozen(detail.record) && Object.isFrozen(detail.record.values))
  assert.deepEqual(Object.keys(detail), ['record', 'state', 'error', 'fileUrl'])
  assert.deepEqual([detail.state, detail.error], ['ready', null])
  const shown = detail.record
  assert.deepEqual(Object.keys(shown), ['id', 'values', 'labels', 'links', 'inline', 'truncated', 'pending', 'actions'])
  assert.equal(shown.id, '1')
  assert.deepEqual(Object.keys(shown.values), ['id', 'title', 'status', 'author_id', 'note', 'cover', 'attachment'], 'no hidden, write-only or absent field')
  assert.deepEqual(shown.labels, { author_id: { 7: 'Ann' } })
  assert.equal(shown.links.title.spa, '/resources/articles/records/2')
  assert.deepEqual(Object.keys(shown.links), ['title'], 'an external link to anything but a web address is left out')
  assert.equal(shown.pending, 1)
  assert.deepEqual(shown.actions.map((move) => [move.action, move.refusal]), [['publish', null], ['archive', 'Locked.']], 'a refused hide_when_refused action is absent')

  // A condition that no longer holds takes its field out.
  const published = await openRecord(RECORD_PATH, { api: recordApi(() => ({ body: reviewRecord({}, { status: 'published' }) })) })
  assert.equal('note' in review(published).detail.record.values, false)
})

/** An inline field `lines` (SKU and a product link) as the manifest sends it, read-only here. */
const linesField = () => field('lines', {
  title: 'Lines',
  type: 'object',
  additionalProperties: false,
  required: ['rows'],
  properties: {
    version: { type: 'string' },
    rows: { type: 'array', maxItems: 50, items: { type: 'object', additionalProperties: false, properties: { id: { type: 'integer' }, sku: field('sku', { title: 'SKU', type: 'string' }), product_id: field('product_id', { title: 'Product', type: ['integer', 'null'] }, { writable: false, relation: { target_resource: 'products', display_field: 'name' } }) } } },
  },
}, { kind: 'inline_related', inline: { resource: 'lines', key: 'id', foreign_key: 'article_id', order_by: 'id', max_items: 50, can_create: false, can_update: false, can_delete: false, reorderable: false } })

test('inline rows arrive beside the data and reach the snapshot with their labels and lock; truncation names its fields', async () => {
  const schema = reviewSchema()
  schema.resources[0].fields.push(linesField())
  const set = { rows: [{ id: 11, sku: 'A', product_id: 5 }, { id: 12, sku: 'B', product_id: null }], version: 'set1', labels: { product_id: { 5: 'Widget' } }, locked: true }
  const app = await openRecord(RECORD_PATH, { schema, api: recordApi(() => ({ body: reviewRecord({ inline: { lines: set }, truncated: ['note'] }) })) })
  const { record: shown } = review(app).detail
  assert.equal('lines' in shown.values, false, 'not a value: the rows are beside the data')
  assert.deepEqual(Object.keys(shown.inline), ['lines'])
  assert.deepEqual(shown.inline.lines.rows, [{ id: 11, sku: 'A', product_id: 5 }, { id: 12, sku: 'B', product_id: null }])
  assert.deepEqual(shown.inline.lines.labels, { product_id: { 5: 'Widget' } })
  assert.equal(shown.inline.lines.locked, true)
  assert.ok(Object.isFrozen(shown.inline.lines) && Object.isFrozen(shown.inline.lines.rows) && Object.isFrozen(shown.inline.lines.rows[0]))
  assert.deepEqual([...shown.truncated], ['note'])
})

test('a failed re-read gives record null, the error and the alert; one in flight stays ready', async () => {
  let reply = () => ({ body: reviewRecord() })
  const app = await openRecord(RECORD_PATH, { api: recordApi((path) => reply(path)) })
  const el = review(app)
  reply = () => ({ body: reviewRecord(), delay: 200 })
  el.refresh()
  await sleep(50)
  assert.equal(el.detail.state, 'ready', 'a re-read in flight')
  assert.ok(el.detail.record)
  await sleep(250)
  reply = () => ({ status: 500, body: { error: { code: 'internal', message: 'Down.' } } })
  el.refresh()
  await until(() => el.detail.state === 'error')
  assert.deepEqual([el.detail.state, el.detail.record, el.detail.error.code, el.detail.error.message], ['error', null, 'internal', 'Down.'])
  assert.match(app.$('main').textContent, /Down\./, 'the alert above the body')
})

test('fileUrl answers for the current snapshot\'s files only, and every earlier function stops', async () => {
  let reply = () => ({ body: reviewRecord() })
  const app = await openRecord(RECORD_PATH, { api: recordApi((path) => reply(path)) })
  const el = review(app)
  const first = el.detail.fileUrl
  assert.match(first('cover'), /\/resources\/articles\/records\/1\/files\/cover\?v=abc123$/)
  assert.match(first('cover', { download: true }), /\?v=abc123&download=1$/)
  assert.equal(first('attachment'), null, 'an empty file')
  assert.equal(first('title'), null, 'not a file')
  assert.equal(first('nope'), null, 'unknown')
  // A refresh publishes a new snapshot with a new function; the old one stops, even for a field both hold.
  reply = () => ({ body: reviewRecord({}, { cover: { ...m17Image, version: 'def456' } }) })
  el.refresh()
  await until(() => el.detail.fileUrl !== first)
  const second = el.detail.fileUrl
  assert.ok(second !== first)
  assert.equal(first('cover'), null, 'the earlier snapshot\'s function')
  assert.match(second('cover'), /\?v=def456$/)
  // A failed re-read retires it too.
  reply = () => ({ status: 500, body: { error: { code: 'internal', message: 'Down.' } } })
  el.refresh()
  await until(() => el.detail.state === 'error')
  assert.equal(second('cover'), null)
  assert.equal(el.detail.fileUrl('cover'), null, 'no record, no file')
})

test('a manifest reload that drops a field and an action under the same record publishes a snapshot without them', async () => {
  let schema = reviewSchema()
  const app = await openRecord(RECORD_PATH, { schema: () => schema })
  const el = review(app)
  const first = el.detail
  const record = first.record
  assert.ok('cover' in record.values)
  assert.match(first.fileUrl('cover'), /\/files\/cover/)
  const kept = record.actions.find((move) => move.action === 'publish')
  schema = reviewSchema()
  schema.resources[0].fields = schema.resources[0].fields.filter((one) => one['x-admin'].name !== 'cover')
  schema.resources[0].actions = schema.resources[0].actions.filter((action) => action.name !== 'publish')
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await until(() => el.detail !== first)
  assert.ok(el.isConnected, 'the same element, not a remount')
  assert.equal('cover' in el.detail.record.values, false)
  assert.equal(el.detail.fileUrl('cover'), null, 'as for an unknown field')
  assert.equal(first.fileUrl('cover'), null, 'and the earlier snapshot\'s function stops')
  assert.deepEqual(el.detail.record.actions.map((move) => move.action), ['archive'])
  // Refused before any dialog opens: a second call made at once isn't told another one is open.
  const twice = [kept.run(), kept.run()]
  assert.deepEqual(await settled(Promise.all(twice)), [{ kind: 'refused', code: 'unavailable' }, { kind: 'refused', code: 'unavailable' }])
  assert.equal(app.writes().length, 0)
})

test('a manifest reload that changes the board\'s fields under the same empty reply publishes them', async () => {
  let schema = boardSchema()
  const app = await openList('/resources/articles', { schema: () => schema, api: listApi(() => boardList([])) })
  const calls = listCalls(app)
  const first = board(app).page
  assert.deepEqual([first.rows.length, [...first.fields]], [0, BOARD_ENTRY.fields])
  // `views` is a column too, so the request doesn't change.
  const fields = BOARD_ENTRY.fields.filter((name) => name !== 'views')
  schema = boardSchema({ screens: { index: { ...BOARD_ENTRY, fields } } })
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await until(() => board(app).page !== first)
  assert.deepEqual([...board(app).page.fields], fields)
  assert.deepEqual(listCalls(app), calls, 'the same request, nothing read again')
})

test('a manifest reload that drops an action under the same reply drops its moves', async () => {
  // Another row action stays, so the list's query doesn't change: the same reply, a new manifest.
  const feature = actionEntry({ name: 'feature', label: 'Feature' })
  let schema = boardSchema({ actions: [actionEntry(), feature] })
  const app = await openList('/resources/articles', { schema: () => schema })
  const calls = listCalls(app).length
  const kept = board(app).page.rows[0].moves[0]
  assert.equal(kept.action, 'publish')
  schema = boardSchema({ actions: [feature] })
  app.dom.window.__backroomCache.revoke('item:unrelated')
  await until(() => board(app).page.rows[0].moves.length === 0)
  assert.equal(board(app).page.rows[0].moves.length, 0)
  assert.equal(listCalls(app).length, calls, 'the same reply')
  // Refused before any dialog opens: a second call made at once isn't told another one is open.
  const twice = [kept.run(), kept.run()]
  assert.deepEqual(await settled(Promise.all(twice)), [{ kind: 'refused', code: 'unavailable' }, { kind: 'refused', code: 'unavailable' }])
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
})

test('a revoked record leaves its last function answering null', async () => {
  const app = await openRecord(RECORD_PATH, { api: recordApi(() => ({ body: reviewRecord() })) })
  const el = review(app)
  const kept = el.detail.fileUrl
  assert.ok(kept('cover'))
  app.dom.window.__backroomCache.revoke('record:articles:1', { revalidate: false })
  await sleep(50)
  assert.equal(kept('cover'), null)
  // The page drops a revoked record from its data at once, and the screen goes with it: the
  // standard page draws no record either.
  assert.equal(el.isConnected, false, 'the screen left with the record')
  assert.ok(review(app) === null, 'and no new one took its place')
  assert.equal(el.details.length, 1, 'it was never handed a record after the revocation')
})

test('a move names the record, sends its version, and a stale one re-reads the record', async () => {
  const stale = { status: 409, body: { error: { code: 'stale_context', message: 'The record changed.' } } }
  let write = () => ({ body: completed() })
  const app = await openRecord(RECORD_PATH, { api: recordApi(() => ({ body: reviewRecord() }), () => write()) })
  const el = review(app)
  const done = el.detail.record.actions[0].run()
  await sleep(150)
  assert.match(app.$('[role=dialog]').textContent, /First/)
  await runDialog(app)
  const [sent] = app.writes()
  assert.deepEqual(sent.body.expected_versions, { 1: 'v1' })
  assert.equal((await done).kind, 'done')
  assert.ok(app.$('[role=dialog]') === null)

  write = () => stale
  await until(() => el.detail.record)
  const before = recordReads(app)
  const lists = listCalls(app).length
  const refused = el.detail.record.actions[0].run()
  await sleep(150)
  await runDialog(app)
  await until(() => recordReads(app) > before)
  assert.ok(recordReads(app) > before, 'the record read again at once')
  assert.equal(listCalls(app).length, lists, 'not a list')
  await closeDialog(app)
  assert.deepEqual(await settled(refused, 1000), { kind: 'refused', code: 'stale' })
})

test('a move drawn before a re-read with a new version is stale without a request', async () => {
  let version = 'v1'
  const app = await openRecord(RECORD_PATH, { api: recordApi(() => ({ body: reviewRecord({ version }) })) })
  const el = review(app)
  const kept = el.detail.record.actions[0]
  version = 'v2'
  el.refresh()
  await until(() => el.detail.record?.actions[0] !== kept)
  assert.deepEqual(await settled(kept.run()), { kind: 'refused', code: 'stale' })
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
  assert.deepEqual(await settled(el.detail.record.actions[1].run()), { kind: 'refused', code: 'unavailable' }, 'refused by the record')
})

// ── Create and edit ──────────────────────────────────────────────────────────────────────────────

const SHEET = 'ext-sheet'
const PRICING = 'ext-pricing'
const SHEET_LAZY = '/vendor/backroom/ext/main/ext/sheet.js?id=s2'
const PRICING_LAZY = '/vendor/backroom/ext/main/ext/pricing.js?id=s3'
const formPanel = (name, extra = {}) => ({ name, tab: null, columns: 2, aside: false, collapsed: false, description: null, ...extra })
const FORM_BOOT = { extensions: [{ id: 'ext', elements: [SHEET, PRICING], stylesheets: [] }] }
const FORM_LAZY = { extensions: [{ id: 'ext', elements: [SHEET, PRICING], stylesheets: [], lazy: [{ url: SHEET_LAZY, elements: [SHEET] }, { url: PRICING_LAZY, elements: [PRICING] }] }] }

/**
 * Articles on three tabs: Main (title, summary), Pricing (a "Pricing" panel bound to `ext-pricing`:
 * quantity, price) and Notes (notes, and a "Stock" panel bound to `ext-pricing` too, not claimed).
 */
const sheetFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }, { tab: 'main', required: true }),
  field('summary', { type: ['string', 'null'] }, { tab: 'main' }),
  field('flag', { type: ['string', 'null'] }, { tab: 'main', visible_when: { op: 'eq', col: 'summary', val: 'show' } }),
  field('quantity', { type: ['integer', 'null'] }, { panel: 'Pricing' }),
  field('price', { type: ['string', 'null'] }, { panel: 'Pricing' }),
  field('notes', { type: ['string', 'null'] }, { tab: 'notes' }),
  field('stock', { type: ['integer', 'null'] }, { panel: 'Stock' }),
]
const TABS = [{ key: 'main', label: 'Main' }, { key: 'pricing', label: 'Pricing' }, { key: 'notes', label: 'Notes' }]

function sheetSchema({ create = ['title', 'summary', 'flag', 'quantity', 'price'], edit = ['title'], tabs = TABS, fields = sheetFields(), label = 'Sheet', bound = true } = {}) {
  const schema = manifest({ fields })
  const pricingPanel = formPanel('Pricing', { tab: 'pricing', ...(bound ? { form_element: PRICING } : {}) })
  const stockPanel = formPanel('Stock', { tab: 'notes', ...(bound ? { form_element: PRICING } : {}) })
  schema.resources[0].layout = { tabs, panels: [pricingPanel, stockPanel], wide: false }
  schema.resources[0].screens = {
    ...(create ? { create: { tag: SHEET, ...(label ? { label } : {}), fields: create } } : {}),
    ...(edit ? { edit: { tag: SHEET, ...(label ? { label } : {}), fields: edit } } : {}),
  }
  return schema
}

/** A form element: keeps its `form`s, calls `form.ready()` on connect unless told not to, and focuses as `focus` says. */
function defineSheet(window, tag, { ready = true, connect, focus } = {}) {
  class Sheet extends window.HTMLElement {
    constructor() {
      super()
      this.forms = []
      this.focused = []
    }
    get form() { return this.forms.at(-1) }
    set form(value) { this.forms.push(value) }
    connectedCallback() {
      connect?.(this)
      if (ready) this.form.ready()
    }
    focusField(name, path) {
      this.focused.push(name)
      return focus ? focus(this, name, path) : false
    }
  }
  window.customElements.define(tag, Sheet)
}

const ROW = { id: 1, title: 'A', summary: null, flag: null, quantity: 4, price: '1.00', notes: 'n', stock: 2 }
const formApi = (write) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && path.startsWith('/resources/articles/records/')) return { body: { data: ROW, labels: {}, version: 'v1', actions: RECORD_ACTIONS } }
  if (method !== 'GET') return write?.(method, body, path) ?? { status: method === 'POST' ? 201 : 200, body: written({ ...ROW, ...body }) }
  return incidental(method, path)
}

const openForm = (path = '/resources/articles/new', { schema = sheetSchema(), api = formApi(), boot = FORM_BOOT, sheet = {}, pricing = {}, define = true, before } = {}) =>
  mount(path, schema, api, {
    bootstrap: boot,
    before: (window) => {
      if (define) {
        defineSheet(window, SHEET, sheet)
        defineSheet(window, PRICING, pricing)
      }
      before?.(window)
    },
  })

const sheetBox = (app, mode = 'create') => app.$(`[data-screen="${mode}"]`)
const sheetState = (app, mode = 'create') => sheetBox(app, mode)?.dataset.body ?? 'gone'
const tabNames = (app) => app.$$('form [role=tablist] [role=tab]').map((tab) => tab.textContent.replace(/\d+$/, '').trim())
const activeTab = (app) => app.$('form [role=tablist] [aria-selected=true]')?.textContent.replace(/\d+$/, '').trim() ?? null
const groupOf = (app, name) => app.$(`[data-form-element="${name}"]`)
const shown = (node) => node && !node.closest('[hidden]')

test('create and edit claim their own fields; the members are the live claimed ones, and the rest stays on its tabs', async () => {
  const app = await openForm()
  assert.equal(sheetState(app), 'custom')
  const el = app.$(SHEET)
  assert.deepEqual(Object.keys(el.form.fields), ['title', 'summary', 'quantity', 'price'], 'claimed and live: flag is hidden by its condition')
  assert.equal(app.fieldInput('title'), undefined, 'a claimed field has no standard control')
  assert.ok(groupOf(app, 'Pricing') === null, 'the covered group mounts nothing')
  assert.equal(app.$$(PRICING).length, 1, 'the independent Stock group mounts its own')
  assert.ok(groupOf(app, 'Stock'))
  assert.equal(tabNames(app).length, 0, 'one remainder tab: no tab bar')
  assert.ok(shown(app.fieldInput('notes')), 'the form starts on the tab with a field left')
  const box = sheetBox(app)
  assert.equal(box.getAttribute('role'), 'group')
  assert.equal(app.$(`#${box.getAttribute('aria-labelledby').replace(/:/g, '\\:')}`).textContent, 'Sheet')
  assert.equal(box.querySelector('button').getAttribute('aria-label'), 'Use standard fields for Sheet')
  // A condition shows a claimed field: it joins the snapshot.
  el.form.set('summary', 'show')
  await sleep(50)
  assert.ok('flag' in app.$(SHEET).form.fields)

  const edit = await openForm('/resources/articles/records/1/edit')
  assert.equal(sheetState(edit, 'edit'), 'custom')
  assert.deepEqual(Object.keys(edit.$(SHEET).form.fields), ['title'])
  assert.deepEqual(tabNames(edit), ['Main', 'Pricing', 'Notes'], 'summary keeps Main in the bar')
  assert.ok(groupOf(edit, 'Pricing'), 'an unclaimed bound group keeps its element')
})

test('the form\'s fields per mode are the server\'s, which decide what a screen may claim', async () => {
  // Written by the Rust suite from an actor's schema entry and the server's own names.
  const { resource, create, edit } = fixture('form-fields.json')
  const app = await openForm()
  const names = app.dom.window.__backroomFormFields
  assert.deepEqual(names(resource, 'create'), create)
  assert.deepEqual(names(resource, 'edit'), edit)
})

test('three tabs, the middle one claimed: two tabs in the bar; going standard brings the third back and keeps the tab', async () => {
  const schema = sheetSchema({ create: ['quantity', 'price'], bound: false })
  const app = await openForm('/resources/articles/new', { schema })
  assert.deepEqual(tabNames(app), ['Main', 'Notes'])
  assert.equal(activeTab(app), 'Main')
  await app.click(app.$$('form [role=tab]').find((tab) => tab.textContent.startsWith('Notes')))
  assert.equal(activeTab(app), 'Notes')
  await app.click(sheetBox(app).querySelector('button'))
  assert.deepEqual(tabNames(app), ['Main', 'Pricing', 'Notes'])
  assert.equal(activeTab(app), 'Notes', 'the current tab is kept')
  assert.equal(sheetState(app), 'gone')
  assert.ok(app.fieldInput('quantity'), 'the claimed fields render in their places')
})

test('the screen sits in the main column beside the aside; the label defaults to the resource\'s', async () => {
  const fields = [...sheetFields(), field('created', { type: ['string', 'null'] }, { panel: 'Side', writable: false })]
  const schema = sheetSchema({ fields, label: null, bound: false })
  schema.resources[0].layout.panels.push(formPanel('Side', { aside: true }))
  const app = await openForm('/resources/articles/records/1/edit', { schema })
  const box = sheetBox(app, 'edit')
  assert.ok(box.parentElement.classList.contains('lg:col-span-2'), 'in the main column')
  assert.equal(box.querySelector('button').getAttribute('aria-label'), 'Use standard fields for Article')
})

/** `sheetSchema` with its Stock panel named `name` (a name a screen's own key must never match). */
function namedStock(name, options = {}) {
  const fields = sheetFields().map((one) => (one['x-admin'].name === 'stock' ? field('stock', { type: ['integer', 'null'] }, { panel: name }) : one))
  const schema = sheetSchema({ fields, ...options })
  schema.resources[0].layout.panels[1].name = name
  return schema
}

test('a bound panel named " screen" keeps its own members, edits and focus beside the form\'s screen', async () => {
  const reject = () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { quantity: ['Too many.'] } } } })
  const app = await openForm('/resources/articles/new', { schema: namedStock(' screen'), api: formApi(reject), sheet: { focus: () => true } })
  assert.equal(sheetState(app), 'custom')
  const own = app.$(`[data-form-element=" screen"] ${PRICING}`)
  assert.ok(own, 'the panel mounts its own element')
  assert.deepEqual(Object.keys(own.form.fields), ['stock'], 'its own field, not the screen\'s claims')
  assert.deepEqual(own.form.set('title', 'X'), { ok: false, code: 'unavailable' }, 'a claimed field isn\'t its member')
  assert.deepEqual(own.form.set('stock', 3), { ok: true })
  const sheet = app.$(SHEET)
  assert.deepEqual(Object.keys(sheet.form.fields), ['title', 'summary', 'quantity', 'price'], 'the screen keeps its claims')
  sheet.form.set('title', 'T')
  await sleep(30)
  await app.submit()
  await sleep(150)
  assert.deepEqual(sheet.focused, ['quantity'], 'a claimed field\'s problem routes to the screen')
  const created = app.writes().filter((call) => call.method === 'POST')
  assert.equal(created[0]?.body.stock, 3)
})

test('a bound panel named " screen" on a resource with no screen gets its fields', async () => {
  const app = await openForm('/resources/articles/new', { schema: namedStock(' screen', { create: null, edit: null }) })
  assert.equal(sheetState(app), 'gone', 'no screen')
  const own = app.$(`[data-form-element=" screen"] ${PRICING}`)
  assert.deepEqual(Object.keys(own.form.fields), ['stock'])
})

test('a covered group\'s lazy tag isn\'t requested; an independent group\'s is', async () => {
  const app = await openForm('/resources/articles/new', { boot: FORM_LAZY, define: false })
  const scripts = app.$$('script[src]').map((script) => script.getAttribute('src'))
  assert.ok(scripts.includes(SHEET_LAZY), 'the screen')
  // Stock (independent) and Pricing (covered) share the tag: request it on create only when Stock shows.
  assert.ok(scripts.includes(PRICING_LAZY), 'the independent group\'s tag')
  for (const script of app.$$('script[src]')) script.dispatchEvent(new app.dom.window.Event('error'))
  const only = sheetSchema({ bound: true })
  only.resources[0].layout.panels = only.resources[0].layout.panels.filter((panel) => panel.name === 'Pricing')
  only.resources[0].fields = sheetFields().filter((one) => one['x-admin'].name !== 'stock')
  const covered = await openForm('/resources/articles/new', { schema: only, boot: FORM_LAZY, define: false })
  assert.deepEqual(covered.$$('script[src]').map((script) => script.getAttribute('src')), [SHEET_LAZY], 'nothing for a covered group')
  for (const script of covered.$$('script[src]')) script.dispatchEvent(new covered.dom.window.Event('error'))
  await sleep(50)
})

test('a 422 on a claimed field focuses it in the screen with no tab switch; badges count the rest; the line names it', async () => {
  const reject = () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { quantity: ['Too many.'], notes: ['Too long.'] } } } })
  const app = await openForm('/resources/articles/new', { api: formApi(reject), schema: sheetSchema({ create: ['title', 'quantity', 'price'], bound: false }), sheet: { focus: () => false } })
  const el = app.$(SHEET)
  el.form.set('title', 'T')
  await sleep(30)
  // Every tab bar drawn on the way: the claimed field's own tab is never opened, even for a moment.
  const drawn = new Set()
  const watch = new app.dom.window.MutationObserver(() => drawn.add(tabNames(app).join(',')))
  watch.observe(app.$('form'), { subtree: true, childList: true, attributes: true })
  await app.submit()
  await sleep(150)
  watch.disconnect()
  assert.ok(![...drawn].some((bar) => bar.includes('Pricing')), `the claimed field's tab stayed shut: ${[...drawn].join(' | ')}`)
  assert.deepEqual(el.focused, ['quantity'], 'the screen was asked first')
  assert.ok(app.dom.window.document.activeElement === sheetBox(app), 'it said no: the container takes focus')
  assert.match(sheetBox(app).textContent, /can’t move to quantity/)
  assert.match(sheetBox(app).querySelector('[data-form-problems]').textContent, /quantity/)
  const badges = app.$$('form [role=tab]').map((tab) => tab.textContent)
  assert.deepEqual(badges, ['Main', 'Notes1'], 'only the remainder\'s problem badges a tab')
  assert.equal(activeTab(app), 'Main', 'no tab switch for the claimed field')
})

test('a decline keeps the remainder\'s nodes and its draft, and the covered group tries its own element', async () => {
  let sheet = null
  const app = await openForm('/resources/articles/new', { sheet: { connect: (el) => (sheet = el) } })
  const notes = app.fieldInput('notes')
  await app.type(notes, 'kept')
  sheet.form.set('quantity', 3)
  await sleep(30)
  sheet.focus?.()
  sheet.form.decline('no')
  await sleep(80)
  assert.equal(sheetState(app), 'gone', 'the screen gave way')
  assert.ok(app.fieldInput('notes') === notes, 'the same node')
  assert.equal(notes.value, 'kept')
  assert.ok(groupOf(app, 'Pricing'), 'the covered group mounts its own element')
  assert.equal(app.$(`[data-form-element="Pricing"] ${PRICING}`).form.fields.quantity.value, 3, 'with the draft')
  assert.ok(app.fieldInput('title'), 'the claimed fields outside it render standard')
})

test('an upload in flight when the screen gives way completes, and the form saves it', async () => {
  let sheet = null
  const fields = [...sheetFields(), field('cover', { type: ['object', 'null'] }, { ...m17FileHints, tab: 'main' })]
  const uploaded = { status: 201, body: { upload: 'upl_cover', name: 'new.png', type: 'image/png', size: 3, expires_at: '2030-01-01T00:00:00Z' }, delay: 300 }
  const api = formApi((method, body, path) => (path === '/uploads' ? uploaded : undefined))
  const app = await openForm('/resources/articles/new', { schema: sheetSchema({ fields }), api, sheet: { connect: (el) => (sheet = el) } })
  const input = app.$('[data-file-input] input[type=file]')
  await m17Choose(app, 'new.png')
  assert.equal(app.calls.filter((call) => call.path === '/uploads').length, 1, 'the upload is in flight')
  sheet.form.decline('no')
  await sleep(80)
  assert.equal(sheetState(app), 'gone')
  assert.ok(app.$('[data-file-input] input[type=file]') === input, 'the file field kept its node')
  await app.type(app.fieldInput('title'), 'T')
  await sleep(400)
  await app.submit()
  await sleep(150)
  const created = app.writes().find((call) => call.method === 'POST' && call.path === '/resources/articles')
  assert.ok(created, 'saved')
  assert.deepEqual(created.body.cover, { upload: 'upl_cover' })
  assert.equal(created.body.title, 'T')
})

test('after the deadline the covered group is standard at once; the explicit switch makes every binding standard', async () => {
  const late = await openForm('/resources/articles/new', { sheet: { ready: false }, before: (window) => { window.__backroomFormReadyMs = 150 } })
  await sleep(300)
  assert.equal(sheetState(late), 'gone')
  assert.ok(groupOf(late, 'Pricing') === null, 'no second wait')
  assert.ok(late.fieldInput('quantity'))

  const app = await openForm('/resources/articles/new')
  assert.equal(groupOf(app, 'Stock').dataset.formState, 'custom')
  await app.click(sheetBox(app).querySelector('button'))
  await sleep(50)
  assert.equal(sheetState(app), 'gone')
  assert.ok(groupOf(app, 'Stock') === null, 'the independent group gave way too')
  assert.ok(groupOf(app, 'Pricing') === null)
  assert.equal(app.$$(PRICING).length, 0)
  assert.ok(app.fieldInput('stock') && app.fieldInput('quantity'))
})

test('focus in the screen moves to the first claimed field with a problem on the switch', async () => {
  const reject = () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { summary: ['Bad.'] } } } })
  const app = await openForm('/resources/articles/new', { api: formApi(reject), schema: sheetSchema({ create: ['title', 'summary'], bound: false }), sheet: { focus: () => false } })
  app.$(SHEET).form.set('title', 'T')
  await sleep(30)
  await app.submit()
  await sleep(150)
  const button = sheetBox(app).querySelector('button')
  button.focus()
  await app.click(button)
  await sleep(80)
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('summary'), 'the standard control of the field with the problem')
})

test('after a decline, focus in the screen moves to a covered group that is still pending', async () => {
  // The screen claims only the Pricing panel, whose own element stays pending after the decline.
  const app = await openForm('/resources/articles/new', { schema: sheetSchema({ create: ['quantity', 'price'] }), pricing: { ready: false } })
  const button = sheetBox(app).querySelector('button')
  button.focus()
  assert.ok(app.dom.window.document.activeElement === button)
  app.$(SHEET).form.decline('no')
  await sleep(120)
  assert.equal(sheetState(app), 'gone')
  const group = groupOf(app, 'Pricing')
  assert.equal(group?.dataset.formState, 'pending', 'the covered group tries its own element')
  const active = app.dom.window.document.activeElement
  assert.ok(active === group || group.contains(active), `focus is on the pending group, not on ${active?.tagName}`)
})

/** The form API with a duplicate source, `/resources/articles/records/1/duplicate`. */
const duplicating = () => {
  const base = formApi()
  return (method, path, body) =>
    method === 'GET' && path === '/resources/articles/records/1/duplicate' ? { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] } } : base(method, path, body)
}

/** Leaves the duplicate for a plain create: the same form, with a new draft source (no prefill). */
const dropSource = async (app) => {
  app.dom.window.history.pushState({}, '', '/admin/resources/articles/new')
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate'))
  await sleep(150)
}

test('the switch holds over a new draft source: the screen stays standard and the claimed fields render once', async () => {
  let mounts = 0
  const app = await openForm('/resources/articles/new?from=1', { api: duplicating(), sheet: { connect: () => mounts++ } })
  assert.equal(sheetState(app), 'custom')
  await app.click(sheetBox(app).querySelector('button'))
  await sleep(50)
  assert.equal(sheetState(app), 'gone')
  const form = app.$('main form')
  await dropSource(app)
  assert.ok(app.$('main form') === form, 'the same form')
  assert.equal(mounts, 1, 'the screen\'s element never mounted again, not even for a pending frame')
  assert.equal(sheetState(app), 'gone', 'still standard')
  assert.equal(app.$$(SHEET).length, 0, 'no screen element')
  assert.equal(app.$$('[data-field="title"]').length, 1, 'the claimed field once, standard')
  assert.ok(groupOf(app, 'Stock') === null, 'the bound groups stay standard too')
})

test('after a decline, a new draft source mounts the screen pending again, and the claimed fields aren\'t drawn beside it', async () => {
  let mounts = 0
  const app = await openForm('/resources/articles/new?from=1', {
    api: duplicating(),
    sheet: { ready: false, connect: (el) => mounts++ === 0 && queueMicrotask(() => el.form.decline('first')) },
    before: (window) => { window.__backroomFormReadyMs = 2000 },
  })
  await sleep(50)
  assert.equal(sheetState(app), 'gone')
  assert.equal(app.$$('[data-field="title"]').length, 1)
  const form = app.$('main form')
  await dropSource(app)
  assert.ok(app.$('main form') === form, 'the same form')
  assert.equal(sheetState(app), 'pending', 'the screen tries again')
  assert.equal(app.$$('[data-field="title"]').length, 0, 'the screen owns the claimed fields while it is pending')
})

test('a screen claiming every field leaves no tab bar, and the bodies equal the standard form\'s', async () => {
  const fields = sheetFields().filter((one) => !['stock', 'flag'].includes(one['x-admin'].name))
  const every = ['title', 'summary', 'quantity', 'price', 'notes']
  const sent = []
  const api = formApi((method, body) => {
    sent.push(body)
    return { status: 201, body: written({ ...ROW, ...body }) }
  })
  const app = await openForm('/resources/articles/new', { schema: sheetSchema({ fields, create: every, bound: false }), api })
  assert.equal(tabNames(app).length, 0)
  const el = app.$(SHEET)
  el.form.set('title', 'T')
  el.form.setDraft('quantity', '3')
  el.form.set('notes', 'N')
  await sleep(30)
  await app.submit()
  await sleep(150)

  const native = await openForm('/resources/articles/new', { schema: sheetSchema({ fields, create: null, bound: false }), api })
  await native.type(native.fieldInput('title'), 'T')
  await native.type(native.fieldInput('quantity'), '3')
  await native.click(native.$$('form [role=tab]').find((tab) => tab.textContent.startsWith('Notes')))
  await native.type(native.fieldInput('notes'), 'N')
  await native.submit()
  await sleep(150)
  assert.equal(sent.length, 2)
  assert.deepEqual(sent[0], sent[1])
})

// ── The demo's screens, on this build's kit ──────────────────────────────────────────────────────

const DEMO_SCREENS_URL = '/vendor/backroom/ext/main/demo/screens.js?id=d1'
const DEMO_SCREENS = new URL('../../../examples/demo-app/extensions/demo/screens.js', import.meta.url)
const DEMO_KIT = new URL('../../test-dist/kit/v1/kit.js', import.meta.url)
const DEMO_TAGS = ['demo-articles-board', 'demo-supplier-review', 'demo-supplier-form']
const DEMO_SCREENS_BOOT = { extensions: [{ id: 'demo', elements: DEMO_TAGS, stylesheets: [], lazy: [{ url: DEMO_SCREENS_URL, elements: DEMO_TAGS }] }] }
let demoKitMapped = false
let demoLoads = 0

/** Runs the demo's `screens.js` in `app`'s window, on this build's kit, then lets the page see it. */
const loadDemoScreens = (app) => loadDemoModule(app, DEMO_SCREENS, DEMO_SCREENS_URL)

/** Runs the demo module `file` in `app`'s window, on this build's kit, then fires its script `url`'s load. */
async function loadDemoModule(app, file, url) {
  if (!demoKitMapped) {
    const { registerHooks } = await import('node:module')
    registerHooks({ resolve: (specifier, context, next) => (specifier === '/vendor/backroom/kit/v1/kit.js' ? { url: DEMO_KIT.href, shortCircuit: true } : next(specifier, context)) })
    demoKitMapped = true
  }
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'customElements')
  globalThis.customElements = app.dom.window.customElements
  try {
    await import(`${file.href}?window=${++demoLoads}`)
  } finally {
    if (saved) Object.defineProperty(globalThis, 'customElements', saved)
    else delete globalThis.customElements
  }
  app.$(`script[src="${url}"]`).dispatchEvent(new app.dom.window.Event('load'))
}

test('the demo\'s articles board lays the page out in lanes, and a card\'s Publish opens the standard dialog', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('title', { type: 'string' }, { show_in_list: true }),
    field('status', { type: 'string', enum: ['draft', 'in_review', 'published'] }, { show_in_list: true }),
    field('published_at', { type: ['string', 'null'], format: 'date-time' }, { show_in_list: true, writable: false }),
    field('author_id', { type: ['integer', 'null'] }, { show_in_list: true, kind: 'relation', relation: { target_resource: 'articles', display_field: 'title' } }),
  ] })
  Object.assign(schema.resources[0], {
    title_field: 'title',
    actions: [actionEntry({ approval: { by: ['admin'], ttl_seconds: 3600 } })],
    screens: { index: { tag: 'demo-articles-board', label: 'Board', fields: ['title', 'status', 'published_at', 'author_id'] } },
  })
  const rows = [
    { id: 1, title: 'Spring mugs', status: 'draft', published_at: null, author_id: 7 },
    { id: 2, title: 'Glaze notes', status: 'in_review', published_at: null, author_id: null },
    { id: 3, title: 'Kiln day', status: 'published', published_at: '2026-12-01T09:00:00Z', author_id: 7 },
  ]
  const reply = { body: listBody(rows, { labels: { author_id: { 7: 'Ann' } }, row_actions: { 1: { publish: null }, 2: { publish: null }, 3: { publish: 'Already published.' } }, versions: { 1: 'v1', 2: 'v1', 3: 'v1' } }) }
  const app = await mount('/resources/articles', schema, listApi(() => reply, () => ({ status: 202, body: awaiting('ap-1') })), { bootstrap: DEMO_SCREENS_BOOT })
  await loadDemoScreens(app)
  await until(() => body(app) === 'custom')
  assert.equal(body(app), 'custom')
  const root = app.$('demo-articles-board').shadowRoot
  const lane = (status) => [...root.querySelectorAll(`[data-lane="${status}"] .card .title`)].map((title) => title.textContent)
  assert.deepEqual([lane('draft'), lane('in_review'), lane('published')], [['Spring mugs'], ['Glaze notes'], ['Kiln day']])
  assert.equal(root.querySelectorAll('h3').length, 0, 'lane headings do not skip from h1 to h3')
  assert.equal(root.querySelectorAll('h2').length, 3, 'each lane uses an h2 heading')
  assert.doesNotMatch(root.querySelector('[data-id="3"]').textContent, /2026-12-01/, 'published date is formatted for the locale instead of raw ISO')
  assert.match(root.querySelector('[data-id="1"]').textContent, /by Ann/)
  const refused = root.querySelector('[data-id="3"] button:not(.title)')
  assert.ok(refused.disabled)
  assert.equal(refused.title, 'Already published.')
  root.querySelector('[data-id="1"] button:not(.title)').click()
  await sleep(150)
  assert.match(app.$('[role=dialog]').textContent, /Spring mugs/)
  await runDialog(app, 'Request approval')
  assert.deepEqual(app.writes().at(-1).body.expected_versions, { 1: 'v1' })
})

test('the demo\'s supplier review links the contract through its snapshot, and the identity card edits its four fields', async () => {
  const supplierFields = () => [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { required: true }),
    field('website', { type: ['string', 'null'] }),
    field('contact_email', { type: ['string', 'null'] }),
    field('country', { type: ['string', 'null'] }),
    field('notes', { type: ['string', 'null'] }, { panel: 'Vetting' }),
    field('contract', { type: ['object', 'null'] }, { ...m17FileHints, show_in_list: false, file: { ...m17FileHints.file, image: false } }),
  ]
  const identity = { tag: 'demo-supplier-form', label: 'Identity', fields: ['name', 'website', 'contact_email', 'country'] }
  const schema = manifest({ fields: supplierFields() })
  Object.assign(schema.resources[0], { title_field: 'name', actions: [], screens: { detail: { tag: 'demo-supplier-review', label: 'Review' }, create: identity, edit: identity } })
  let supplier = { id: 1, name: 'Clayworks', website: 'https://clay.example', contact_email: 'hi@clay.example', country: 'NL', notes: null, contract: { name: 'contract.pdf', type: 'application/pdf', size: 10, version: 'c1' } }
  const api = (method, path, body) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'GET' && path === '/resources/articles/records/1') return { body: record(supplier, { actions: {} }) }
    if (method !== 'GET') return { status: 201, body: written({ ...supplier, ...body }) }
    return incidental(method, path)
  }
  const app = await mount('/resources/articles/records/1', schema, api, { bootstrap: DEMO_SCREENS_BOOT })
  await loadDemoScreens(app)
  await until(() => detailBody(app) === 'custom')
  const root = app.$('demo-supplier-review').shadowRoot
  assert.match(root.textContent, /Clayworks/)
  const links = [...root.querySelectorAll('a')].map((anchor) => anchor.getAttribute('href'))
  assert.ok(links.some((href) => /\/files\/contract\?v=c1$/.test(href)), links.join(' '))
  assert.ok(links.some((href) => /\/files\/contract\?v=c1&download=1$/.test(href)))
  assert.ok(links.includes('https://clay.example'), 'the website is a link')
  // A stored website that isn't a web address shows as text.
  supplier = { ...supplier, website: 'javascript:alert(1)' }
  const unsafe = await mount('/resources/articles/records/1', schema, api, { bootstrap: DEMO_SCREENS_BOOT })
  await loadDemoScreens(unsafe)
  await until(() => detailBody(unsafe) === 'custom')
  const shadow = unsafe.$('demo-supplier-review').shadowRoot
  assert.match(shadow.textContent, /javascript:alert\(1\)/)
  assert.equal([...shadow.querySelectorAll('a')].filter((anchor) => anchor.getAttribute('href')?.startsWith('javascript')).length, 0, 'no link to it')

  const created = await mount('/resources/articles/new', schema, api, { bootstrap: DEMO_SCREENS_BOOT })
  await loadDemoScreens(created)
  await until(() => sheetState(created) === 'custom')
  const inputs = [...created.$('demo-supplier-form').shadowRoot.querySelectorAll('input')]
  assert.equal(inputs.length, 4)
  const typeInto = async (input, text) => {
    input.value = text
    input.dispatchEvent(new created.dom.window.Event('input', { bubbles: true, composed: true }))
    await sleep(30)
  }
  await typeInto(inputs[0], 'Glazeco')
  await typeInto(inputs[3], 'be')
  await created.type(created.fieldInput('notes'), 'Checked.')
  await created.submit()
  await sleep(150)
  assert.deepEqual(JSON.parse(created.raws.at(-1)), { name: 'Glazeco', country: 'BE', notes: 'Checked.' })
})

test('A read-only session: the supplier form screen\'s edits are refused, the rest of the form is read-only, and nothing is sent; a session that may write saves', async () => {
  const supplierFields = () => [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { required: true }),
    field('website', { type: ['string', 'null'] }),
    field('contact_email', { type: ['string', 'null'] }),
    field('country', { type: ['string', 'null'] }),
    field('notes', { type: ['string', 'null'] }, { panel: 'Vetting' }),
  ]
  const identity = { tag: 'demo-supplier-form', label: 'Identity', fields: ['name', 'website', 'contact_email', 'country'] }
  const supplier = { id: 1, name: 'Clayworks', website: 'https://clay.example', contact_email: 'hi@clay.example', country: 'NL', notes: null }
  for (const readOnly of [true, false]) {
    const actor = { id: 'user:3', display_name: 'Mia Moreau', impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: readOnly, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } }
    const schema = manifest({ fields: supplierFields(), actor })
    Object.assign(schema.resources[0], { title_field: 'name', actions: [], screens: { create: identity, edit: identity } })
    const api = (method, path, body) => {
      if (shellRead(method, path)) return incidental(method, path)
      if (method === 'GET' && path === '/resources/articles/records/1') return { body: record(supplier, { actions: {} }) }
      if (method === 'PATCH') return { body: written({ ...supplier, ...body }) }
      if (method !== 'GET') return { status: 201, body: written({ ...supplier, ...body }) }
      return incidental(method, path)
    }
    for (const [path, mode] of [['/resources/articles/new', 'create'], ['/resources/articles/records/1/edit', 'edit']]) {
      const app = await mount(path, schema, api, { bootstrap: DEMO_SCREENS_BOOT })
      await loadDemoScreens(app)
      await until(() => sheetState(app, mode) === 'custom')
      const inputs = [...app.$('demo-supplier-form').shadowRoot.querySelectorAll('input')]
      assert.equal(inputs.length, 4)
      inputs[0].value = 'Glazeco'
      inputs[0].dispatchEvent(new app.dom.window.Event('input', { bubbles: true, composed: true }))
      await sleep(30)
      const notes = app.fieldInput('notes')
      assert.equal(notes.readOnly, readOnly, `${path}: the native field outside the screen`)
      assert.equal(notes.disabled, false)
      await app.type(notes, 'Checked.')
      await app.submit()
      await sleep(150)
      const sent = app.writes().filter((call) => call.path.startsWith('/resources/articles'))
      if (readOnly) {
        assert.deepEqual(sent, [], `${path}: nothing is sent`)
        assert.ok(app.$('[data-read-only-reason]'), `${path}: the save bar says why`)
      } else {
        assert.equal(sent.length, 1, path)
        assert.equal(JSON.parse(app.raws.at(-1)).name, 'Glazeco', `${path}: the screen's edit is saved`)
      }
    }
  }
})

// ── The demo's React sheet: the recipe's built module, as the demo embeds it ─────────────────────

const SHEET_TAG = 'catalog-product-sheet'
const SHEET_URL = '/vendor/backroom/ext/main/catalog/product-sheet.js?id=c1'
const SHEET_MODULE = new URL('../../../examples/demo-app/extensions/catalog/product-sheet.js', import.meta.url)
const CATALOG_BOOT = { extensions: [{ id: 'catalog', elements: [SHEET_TAG], stylesheets: [], lazy_only: true, lazy: [{ url: SHEET_URL, elements: [SHEET_TAG] }] }] }
const PRODUCT_PATH = '/resources/products/records/1'
/** A read of the product's record, with or without a query. */
const isProduct = (path) => path === PRODUCT_PATH || path.startsWith(`${PRODUCT_PATH}?`)

/** The products, with the sheet as their record body, and the articles beside them; `ops` reads no unit cost. */
function catalogSchema({ ops = false } = {}) {
  const schema = manifest({
    actor: ops ? { id: 'user:2', roles: ['ops'], is_admin: false, can_manage_tokens: false } : {},
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('name', { type: 'string' }, { show_in_list: true, required: true }),
      field('price', { type: 'string', format: 'decimal' }, { show_in_list: true }),
      field('stock', { type: 'integer' }, { show_in_list: true }),
      ...(ops ? [] : [field('cost_cents', { type: ['integer', 'null'] })]),
      field('image', { type: ['object', 'null'] }, { ...m17FileHints, show_in_list: false }),
    ],
  })
  Object.assign(schema.resources[0], { slug: 'products', label: 'Product', plural_label: 'Products', title_field: 'name', actions: [], screens: { detail: { tag: SHEET_TAG, label: 'Sheet' } } })
  schema.resources.push(resourceEntry({
    title_field: 'title',
    fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('title', { type: 'string' }, { show_in_list: true })],
  }))
  return schema
}

const product = ({ ops = false } = {}) => ({ id: 1, name: 'Stoneware mug', price: '12.50', stock: 40, ...(ops ? {} : { cost_cents: 525 }), image: { name: 'mug.png', type: 'image/png', size: 10, version: 'i1' } })

const catalogApi = ({ ops = false } = {}) => (method, path) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && isProduct(path)) return { body: record(product({ ops }), { actions: {} }) }
  if (method === 'GET' && /^\/resources\/articles\/records\/2(\?|$)/.test(path)) return { body: record({ id: 2, title: 'Kiln day' }, { actions: {} }) }
  if (method === 'GET' && isRows(path, 'products')) return { body: listBody([product({ ops })]) }
  if (method === 'GET' && isRows(path)) return { body: listBody([{ id: 2, title: 'Kiln day' }]) }
  return incidental(method, path)
}

const sheet = (app) => app.$(SHEET_TAG)?.shadowRoot
const sheetScripts = (app) => app.$$(`script[src="${SHEET_URL}"]`).length
const productReads = (app) => app.calls.filter((call) => call.method === 'GET' && isProduct(call.path)).length

test('the demo\'s React sheet shows the unit cost to an admin only, and only a product\'s record downloads it', async (t) => {
  for (const ops of [false, true]) {
    const app = await mount(PRODUCT_PATH, catalogSchema({ ops }), catalogApi({ ops }), { bootstrap: CATALOG_BOOT })
    await until(() => sheetScripts(app) === 1)
    await loadDemoModule(app, SHEET_MODULE, SHEET_URL)
    await until(() => detailBody(app) === 'custom' && sheet(app)?.querySelector('h2'))
    const root = sheet(app)
    assert.match(root.querySelector('h2').textContent, /Stoneware mug/)
    assert.match(root.textContent, /€12\.50/)
    assert.match(root.querySelector('img').getAttribute('src'), /\/files\/image\?v=i1$/, 'the image through the snapshot\'s file URL')
    if (ops) assert.ok(root.querySelector('[data-field="cost_cents"]') === null, 'no unit cost for ops')
    else assert.equal(root.querySelector('[data-field="cost_cents"]').textContent, '€5.25')
    assert.ok(app.$$('style').every((style) => !style.textContent.includes('.sheet')), 'no style element in the page')
    assert.equal(productReads(app), 1)
  }

  // The list, both forms and another resource's record leave the module alone; a product's record asks for it once.
  const app = await mount('/resources/products', catalogSchema(), catalogApi(), { bootstrap: CATALOG_BOOT })
  for (const path of ['/resources/products', '/resources/products/new', `${PRODUCT_PATH}/edit`, '/resources/articles/records/2']) {
    if (path !== '/resources/products') await visit(app, path)
    assert.equal(sheetScripts(app), 0, path)
  }
  assert.equal(app.$$('link').filter((link) => link.getAttribute('href')?.includes('/catalog/')).length, 0, 'no stylesheet to preload')
  let start = performance.now()
  await visit(app, PRODUCT_PATH)
  assert.equal(sheetScripts(app), 1)
  await loadDemoModule(app, SHEET_MODULE, SHEET_URL)
  await until(() => detailBody(app) === 'custom' && sheet(app)?.querySelector('h2'))
  const cold = performance.now() - start
  await visit(app, '/resources/products')
  start = performance.now()
  await visit(app, PRODUCT_PATH)
  await until(() => detailBody(app) === 'custom' && sheet(app)?.querySelector('h2'))
  const warm = performance.now() - start
  assert.equal(sheetScripts(app), 1, 'one script, however often the record opens')

  // A module that never arrives: the standard body at the deadline, from the read already held.
  const held = await mount(PRODUCT_PATH, catalogSchema(), catalogApi(), { bootstrap: CATALOG_BOOT, before: (window) => { window.__backroomFormReadyMs = 600 } })
  start = performance.now()
  await until(() => detailBody(held) === 'native', 2000)
  const deadline = performance.now() - start
  assert.equal(productReads(held), 1, 'nothing read again')
  assert.equal(sheetScripts(held), 1, 'nothing requested again')
  assert.match(held.$('main').textContent, /Stoneware mug/)
  // Indications only (jsdom, the visits' own waits included): the browser check measures for real.
  t.diagnostic(`React sheet in jsdom: cold ${cold.toFixed(0)} ms, warm ${warm.toFixed(0)} ms, held module native after ${deadline.toFixed(0)} ms`)
})

// ── Everywhere ───────────────────────────────────────────────────────────────────────────────────

test('a related list of a resource with a board shows its table', async () => {
  const schema = reviewSchema()
  schema.resources[0].screens = { ...schema.resources[0].screens, index: { tag: BOARD, label: 'Board', fields: ['title'] } }
  const app = await openRecord(`${RECORD_PATH}?tab=related.articles.author_id`, { schema, boot: { extensions: [{ id: 'ext', elements: [REVIEW, BOARD], stylesheets: [] }] }, before: (window) => defineBoard(window) })
  await sleep(50)
  assert.ok(app.$(BOARD) === null, 'no board in a related list')
  assert.ok(app.$(REVIEW) === null, 'no review on another tab')
})

test('a list, a record and a form without screens cost nothing: no script, deadline or registry change', async () => {
  const timers = []
  const set = globalThis.setTimeout
  globalThis.setTimeout = (fn, ms, ...rest) => {
    timers.push(ms)
    return set(fn, ms, ...rest)
  }
  const stats = []
  const lazy = { extensions: [{ id: 'ext', elements: [BOARD, REVIEW, SHEET], stylesheets: [], lazy: [{ url: SCREENS_URL, elements: [BOARD, REVIEW, SHEET] }] }] }
  const apiFor = (path) => (path === RECORD_PATH ? recordApi() : path.endsWith('/new') ? formApi() : listApi())
  try {
    for (const [path, schema] of [['/resources/articles', boardSchema({ screens: null })], [RECORD_PATH, reviewSchema({ screens: null })], ['/resources/articles/new', sheetSchema({ create: null, edit: null, bound: false })]]) {
      const app = await mount(path, schema, apiFor(path), { bootstrap: lazy })
      assert.equal(app.$$('script[src]').length, 0, path)
      assert.ok(app.$('[data-screen-toggle]') === null)
      assert.ok(app.$('[data-screen]') === null)
      stats.push(app.dom.window.__backroomExtensions.stats())
      const bare = await mount(path, schema, apiFor(path), { bootstrap: {} })
      stats.push(bare.dom.window.__backroomExtensions.stats())
    }
  } finally {
    globalThis.setTimeout = set
  }
  assert.equal(timers.filter((ms) => ms === 3000).length, 0, 'no readiness deadline')
  for (let index = 0; index < stats.length; index += 2) assert.deepEqual(stats[index], stats[index + 1], 'the same as without extensions')
})

test('preset action moves are discoverable only in that view', async () => {
  const schema = boardSchema({ actions: [actionEntry({ views: ['mine'] })], extra: { views: [{ name: 'mine', label: 'Mine', help: null, badge: null, count: false }] } })
  const app = await openList('/resources/articles', { schema })
  assert.equal(board(app).page.rows[0].moves.length, 0)
  await app.click(app.$('[data-view=mine]'))
  assert.equal(board(app).page.rows[0].moves[0]?.action, 'publish')
})
