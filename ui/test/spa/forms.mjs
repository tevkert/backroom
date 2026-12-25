// SPA tests: forms, conditions, shapes, file fields and validation.
import assert from 'node:assert/strict'
import { NO_ACTORS, RECORD_ACTIONS, auditPage, countOf, incidental, isCount, mount, named, open, page, record, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, addFilter, article, assertRendered, auditRows, bare, cacheApi, choose, completed, createdAs, detachable, dialogForm, editableRecord, entry, field, filterPanel, fixture, go, group, heading, i18nCore, isRows, keydown, listPage, lists, m10Manifest, m12Manifest, m16Article, m16Manifest, m16Record, m16WriteManifest, m17Choose, m17FileSchema, m17Image, m17PageApi, m17PageSchema, m17Saved, m17Section, m17Settings, m28bInline, m30Banner, m30BannerSchema, m8Manifest, moveItem, m9Manifest, manifest, markdownCases, markdownFields, markdownRecord, panelButton, params, pick, popTo, press, recordReply, rejected, roundThreeFields, roundThreeRow, rows3, rowsOf, ruBootstrap, ruCatalog, shapes, sidecar, tabbed, tagChips, topicsPage, typeIn, valueCard, widgetItem, widgetSlot, withAction, withCount, withDashboard, withTrash, written, toastTexts, waitFor } from './fixtures.mjs'

test('create forms keep typed values and submit typed scalars', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('title', { type: 'string' }, { required: true }),
      field('tags', { type: 'array', items: { type: 'string' } }),
      field('flags', { type: 'array', items: { type: 'boolean' } }),
      field('meta', { type: 'object' }, { raw_json: true, required: true }),
      field('featured', { type: 'boolean' }, { required: true }),
      field('enabled', { type: 'boolean' }),
    ],
  })
  const app = await mount('/resources/articles/new', schema, createdAs({ data: { id: 7 } }))
  await app.type(app.fieldInput('title'), 'Hello')
  assert.equal(app.fieldInput('title').value, 'Hello')
  await app.type(app.fieldInput('tags'), 'red,')
  assert.equal(app.fieldInput('tags').value, 'red,')
  await app.type(app.fieldInput('tags'), 'red, blue')
  await app.type(app.fieldInput('flags'), 'true, false')
  await app.type(app.fieldInput('meta'), '{"a":1}')
  await app.submit()
  assert.deepEqual(app.writes(), [{
    method: 'POST',
    path: '/resources/articles',
    body: { title: 'Hello', tags: ['red', 'blue'], flags: [true, false], meta: { a: 1 }, featured: false },
  }])
})

test('edits send cleared strings instead of dropping them', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('summary', { type: 'string' })] })
  const app = await mount('/resources/articles/records/1/edit', schema, (method) =>
    method === 'GET' ? { body: { data: { id: 1, summary: 'old' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : { body: { data: { id: 1, summary: '' }, version: 'v1', links: {} } })
  await app.type(app.fieldInput('summary'), '')
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'PATCH', path: '/resources/articles/records/1', body: { summary: '' } }])
})

test('a writable key field is part of the create form', async () => {
  const schema = manifest({ idField: 'slug', fields: [field('slug', { type: 'string' }, { required: true }), field('title', { type: 'string' })] })
  const app = await mount('/resources/articles/new', schema, createdAs({ data: { slug: 'x' } }))
  assert.ok(app.fieldInput('slug'), 'slug input is rendered')
})

test('forms follow the visibility, default, and placeholder hints', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { required: true, placeholder: 'A short headline' }),
    field('status', { type: 'string', enum: ['draft', 'published'], default: 'draft' }),
    field('priority', { type: 'integer', enum: [1, 2] }),
    field('slug', { type: 'string' }, { hide_on_update: true, writable_on_update: false }),
    field('notes', { type: 'string' }, { hide_on_create: true, writable_on_create: false, hide_on_detail: true }),
  ]
  const created = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  assert.equal(created.fieldInput('title').placeholder, 'A short headline')
  assert.equal(created.fieldInput('notes'), undefined, 'hidden on create')
  assert.equal(created.fieldInput('status').selectedOptions[0].textContent, 'Draft', 'the default is the initial value')
  await created.type(created.fieldInput('title'), 'Hello')
  await created.type(created.fieldInput('slug'), 'hello')
  const priority = created.fieldInput('priority')
  priority.value = '1'
  priority.dispatchEvent(new created.dom.window.Event('change', { bubbles: true }))
  await created.submit()
  assert.deepEqual(created.writes()[0].body, { title: 'Hello', status: 'draft', slug: 'hello', priority: 2 }, 'enum choices keep their JSON type')

  const record = { id: 1, title: 'Hello', status: 'draft', slug: 'hello', notes: 'secret' }
  const edited = await mount('/resources/articles/records/1/edit', manifest({ fields }), () => ({ body: { data: record, labels: {}, version: 'v1', actions: RECORD_ACTIONS } }))
  assert.equal(edited.fieldInput('slug'), undefined, 'hidden on update')
  assert.ok(edited.fieldInput('notes'))

  const detail = await mount('/resources/articles/records/1', manifest({ fields }), () => ({ body: { data: record, labels: {}, version: 'v1', actions: RECORD_ACTIONS } }))
  const terms = detail.$$('dt').map((term) => term.textContent)
  assert.ok(terms.includes('slug') && !terms.includes('notes'), terms.join(','))
})

test('a new list reply keeps the header row: the select-all box is the same element', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('title', { type: 'string' }, { searchable: true, show_in_list: true })] })
  // A bulk action, so the rows have boxes to select them for it.
  schema.resources[0].actions = [actionEntry()]
  const app = await mount('/resources/articles', schema, withCount((method, path) => (isRows(bare(path)) ? listPage([{ id: 1, title: path.includes('q=') ? 'found' : 'a' }]) : incidental(method, path)), 1))
  const before = app.$('input[aria-label="Select all"]')
  assert.ok(before, 'the header is there')
  await app.type(app.$('input[aria-label="Search"]'), 'f')
  await sleep(400)
  assert.match(app.$('tbody').textContent, /found/, 'the second reply landed')
  assert.ok(app.$('input[aria-label="Select all"]') === before, 'the header wasn\'t remounted')
})

test('filters are chips: added from the menu, applied as they are checked, removed with ✕', async () => {
  const app = await mount('/resources/articles', m8Manifest(), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await addFilter(app, 'status')
  assert.equal([...filterPanel(app).querySelectorAll('button')].some((button) => button.textContent === 'Apply'), false, 'no Apply button')
  const draft = [...filterPanel(app).querySelectorAll('label')].find((label) => label.textContent.includes('Draft')).querySelector('input')
  await app.click(draft)
  assert.equal(lists(app).at(-1), '/resources/articles?filter%5Bstatus%5D%5Bin%5D=draft', 'a check applies at once')
  assert.ok(filterPanel(app), 'and the panel stays open for another value')
  await press(app, 'Escape')
  assert.ok(filterPanel(app) === null)
  await app.click(app.$('button[aria-label="Remove filter status"]'))
  assert.equal(lists(app).at(-1), '/resources/articles')
})

test('the default-sort column reverses on click and goes back to the clean URL', async () => {
  const app = await mount('/resources/articles', m8Manifest({ default_sort: '-title' }), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('button[aria-label="Sort by title"]'))
  assert.equal(lists(app).at(-1), '/resources/articles?sort=title')
  await app.click(app.$('button[aria-label="Sort by title"]'))
  assert.equal(lists(app).at(-1), '/resources/articles')
})

test('the select-all box keeps its look but selects nothing while the previous rows stand in for a new query', async () => {
  // A bulk action, so the rows have boxes, and a selection would open its bar.
  const app = await mount('/resources/articles', m8Manifest({ actions: [actionEntry()] }), withCount((method, path) => (isRows(bare(path)) ? { ...listPage([{ id: 1, title: 'a' }]), delay: path.includes('sort=') ? 600 : 0 } : incidental(method, path)), 1))
  const selectAll = () => app.$('thead input[aria-label="Select all"]')
  assert.equal(selectAll().disabled, false)
  await app.click(app.$('button[aria-label="Sort by title"]'))
  assert.equal(selectAll().disabled, false, 'not greyed out while the sorted rows load')
  assert.equal(app.$('button[aria-label="Sort by title"]').getAttribute('aria-busy'), 'true', 'the clicked sort header says it is busy')
  assert.ok(app.$('button[aria-label="Sort by title"]').hasAttribute('data-busy'), 'with its underline')
  selectAll().click()
  await sleep(20)
  assert.equal(selectAll().checked, false, 'a click selects none of the previous rows')
  assert.ok(app.$('[data-bulk]') === null, 'and opens no bulk bar')
  await sleep(600)
  selectAll().click()
  await sleep(20)
  assert.equal(selectAll().checked, true, 'it works once they land')
  assert.ok(app.$('button[aria-label="Sort by title"]').getAttribute('aria-busy') === null, 'and the sort header is busy no more')
})

test('an empty password on edit is left out, not sent', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }),
    field('password', { type: 'string' }, { write_only: true, writable_on_update: true, kind: 'password' }),
  ]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method) =>
    method === 'GET' ? { body: { data: { id: 1, name: 'Ada' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : { body: { data: { id: 1, name: 'Ada L' }, version: 'v1', links: {} } })
  assert.equal(app.fieldInput('password').type, 'password')
  await app.type(app.fieldInput('name'), 'Ada L')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { name: 'Ada L' })
})

test('the save bar counts unsaved changes, ⌘S saves with the starting version, and a 409 can overwrite', async () => {
  let patches = 0
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method) => {
    if (method === 'PATCH') {
      patches += 1
      if (patches === 1) return { status: 409, body: { error: { code: 'record_changed', message: 'This record changed since you read it.' } } }
      if (patches === 2) return { status: 500, body: { error: { code: 'internal_error', message: 'Server error.' } } }
      return { body: { data: article({ title: 'Mine' }), version: 'v3', links: {} } }
    }
    return patches === 0 ? recordReply() : recordReply(article({ status: 'draft' }), 'v2')
  })
  await app.type(app.fieldInput('title'), 'Mine')
  assert.match(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes \(1\)/)
  await app.type(app.fieldInput('meta'), '{ not json')
  assert.match(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes \(2\)/, 'an unparsable JSON edit counts')
  await app.type(app.fieldInput('meta'), '')
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true, cancelable: true }))
  await sleep(300)
  assert.equal(app.preconditions[0], '"v1"')
  const dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /changed since you opened it/)
  assert.match(dialog.textContent, /Theirs: Draft/)
  await app.click(app.button('Overwrite with mine'))
  assert.equal(app.preconditions[1], '"v2"', 'the retry uses the newer version')
  assert.deepEqual(app.writes()[1].body, app.writes()[0].body, 'with the same fields')
  await app.submit()
  assert.equal(app.preconditions[2], '"v1"', 'a failed retry keeps the starting version')
})

test('Reload after a 409 starts again from the newer values', async () => {
  let patches = 0
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method) => {
    if (method === 'PATCH') {
      patches += 1
      return patches === 1 ? { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } } : { body: { data: article(), version: 'v3', links: {} } }
    }
    return patches === 0 ? recordReply() : recordReply(article({ title: 'Theirs' }), 'v2')
  })
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  await sleep(100)
  await app.click(app.button('Reload'))
  assert.equal(app.fieldInput('title').value, 'Theirs')
  assert.doesNotMatch(app.$('[role=region][aria-label=Save]').textContent, /Unsaved/)
  await app.type(app.fieldInput('body'), 'More')
  await app.submit()
  assert.equal(app.preconditions.at(-1), '"v2"')
})

test('server field errors are summarized and the first invalid field gets focus', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method) =>
    method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Too long.'], body: ['Bad.'] } } } }
      : recordReply())
  await app.type(app.fieldInput('body'), 'x')
  await app.submit()
  await sleep(100)
  const summary = app.$$('[role=alert], .rounded-lg').find((element) => element.textContent.includes('Fix these 2 fields'))
  assert.ok(summary, 'a summary lists both fields')
  assert.equal(app.dom.window.document.activeElement, app.fieldInput('title'))
})

test('Cancel on a form opened in a fresh tab goes to the record', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), () => recordReply())
  await app.type(app.fieldInput('title'), 'Changed')
  await app.click(app.button('Cancel'))
  await sleep(200)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
})

test('a 422 naming fields the form does not show still says so', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method) =>
    method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { 'If-Match': ['Give one version.'] } } } }
      : recordReply())
  await app.type(app.fieldInput('title'), 'x')
  await app.submit()
  await sleep(100)
  assert.match(app.$('main').textContent, /Give one version\./)
})

test('clearing a new field back to blank is not an unsaved change', async () => {
  const app = await mount('/resources/articles/new', m9Manifest(), incidental)
  await app.type(app.fieldInput('body'), 'a')
  assert.match(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes \(1\)/)
  await app.type(app.fieldInput('body'), '')
  assert.doesNotMatch(app.$('[role=region][aria-label=Save]').textContent, /Unsaved/)
})

test('a form with one panel keeps its heading, and JSON prefills are parsed', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { panel: 'Content', required: true }),
    field('meta', { type: ['object', 'null'] }, { raw_json: true, panel: 'Content' }),
  ]
  const app = await mount('/resources/articles/new?fill%5Bmeta%5D=%7B%22rank%22%3A1%7D', manifest({ fields }), (method, path) =>
    method === 'POST' ? { status: 201, body: { data: { id: 1 }, version: 'v1', links: {} } } : incidental(method, path))
  assert.ok(app.$$('form h2').some((heading) => heading.textContent === 'Content'))
  await app.type(app.fieldInput('title'), 'T')
  await app.submit()
  assert.deepEqual(app.writes()[0].body.meta, { rank: 1 })
})

test('Cancel on a changed form goes back one step', async () => {
  const app = await mount('/resources/articles', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/resources/articles/records/1') return recordReply()
    if (path.startsWith('/resources/articles')) return { body: { data: [article()], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  await app.click(app.$('tbody tr'))
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  await app.click(app.button('Edit'))
  await app.type(app.fieldInput('title'), 'Edited')
  await app.click(app.button('Cancel'))
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  assert.ok(app.$('[role=dialog]') === null)
})

test('a sole panel named Details keeps its heading', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { panel: 'Details' })]
  const app = await mount('/resources/articles/new', manifest({ fields }), incidental)
  assert.ok(app.$$('form h2').some((heading) => heading.textContent === 'Details'))
})

test('clearing an edited empty string is still an unsaved change', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), () => recordReply(article({ body: '' })))
  await app.type(app.fieldInput('body'), 'x')
  await app.type(app.fieldInput('body'), '')
  assert.match(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes \(1\)/, 'the form would save null')
})

test('named filters: a toggle chip, a typed value, and the bare filter[name]=v form', async () => {
  const filters = [
    { name: 'low_stock', label: 'Low stock', help: null, input_schema: { type: 'boolean', const: true, title: 'Low stock' } },
    { name: 'color', label: 'Color', help: null, input_schema: { type: 'string', title: 'Color' } },
  ]
  const app = await mount('/resources/articles', m12Manifest({ filters }), () => page([{ id: 1, title: 'Hello' }]))
  await addFilter(app, 'Low stock')
  assert.match(app.dom.window.location.search, /filter%5Blow_stock%5D=true/)
  assert.equal(app.$$('[role=menu] [role=menuitemcheckbox]').find((item) => item.textContent.includes('Low stock'))?.getAttribute('aria-checked'), 'true', 'the menu stays open, its toggle checked')
  assert.match(app.$('main').textContent, /Low stock/)
  await addFilter(app, 'Color')
  const input = filterPanel(app).querySelector('input')
  await app.type(input, 'green')
  await press(app, 'Enter', input)
  assert.match(app.$('main').textContent, /Color: green/)
  assert.ok(rowsOf(app).at(-1).includes('filter%5Bcolor%5D=green'))
})

test('home links: the sidebar, the palette, and the breadcrumbs open the default view', async () => {
  const schema = m12Manifest({ home: '?view=unpaid' })
  const app = await mount('/resources/articles/records/1', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'Hello' }, labels: {}, version: 'v', actions: {} } } : page([])))
  const nav = app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles')
  assert.equal(nav.getAttribute('href'), '/admin/resources/articles?view=unpaid')
  const links = app.$$('a').filter((anchor) => anchor.textContent.trim() === 'Articles')
  assert.ok(links.length >= 2, 'the sidebar and the breadcrumb')
  const crumb = links.at(-1)
  assert.equal(crumb?.getAttribute('href'), '/admin/resources/articles?view=unpaid')
})

test('a stored count is reused for 30 seconds, then refetched, and cleared by a denial', async () => {
  let counts = 0
  const realNow = Date.now
  let shift = 0
  Date.now = () => realNow() + shift
  try {
    const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
      if (path.startsWith('/resources/articles/count')) return { body: { total: ++counts, exact: true } }
      if (path === '/resources/articles/records/1') return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
      if (shellRead(method, path)) return incidental(method, path)
      return page([{ id: 1, title: 'Hello' }])
    })
    const away = async () => {
      app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard').click()
      await sleep(80)
      app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles').click()
      await sleep(150)
    }
    await away()
    assert.equal(counts, 1, 'fresh within 30 seconds')
    shift = 31_000
    await away()
    assert.equal(counts, 2, 'refetched after 30 seconds')
    app.$$('a').find((anchor) => anchor.textContent === 'Hello').click()
    await sleep(200)
    app.dom.window.history.back()
    await sleep(200)
    // The denial cleared the stored count (the restarted reads may fetch it once more on the way).
    assert.ok(counts >= 3, `a denial cleared the stored count (${counts})`)
  } finally {
    Date.now = realNow
  }
})

test('a 200 ms reply shows placeholders between 50 and 100 ms, then the rows', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage(auditRows('a', 3)), delay: 200 } : incidental(method, path)))
  go(app, 'Audit')
  await sleep(30)
  assert.ok(app.$('[data-pending="shown"]') === null, 'not at 30 ms')
  await sleep(70)
  assert.ok(app.$('[data-pending="shown"]'), 'shown by 100 ms')
  assert.ok(app.$$('[data-pending] .skeleton').length > 0)
  await sleep(200)
  assert.ok(app.$('[data-pending]') === null, 'gone after the reply')
})

test('a hung gate commits at about 50 ms with placeholders', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage([]), delay: 2000 } : incidental(method, path)))
  go(app, 'Audit')
  await sleep(25)
  assert.equal(heading(app), 'Dashboard')
  assert.equal(app.$('nav a[aria-current=page]').textContent.trim(), 'Audit log', 'the sidebar follows the URL at once')
  await sleep(65)
  assert.equal(heading(app), 'Audit log')
  assert.ok(app.$('main [data-pending]'))
})

test('a placeholder list uses the last known row count of this tab', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path.startsWith('/audit?actor')) return { body: auditPage([]), delay: 400 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('a', 3)), delay: 120 }
    return incidental(method, path)
  })
  go(app, 'Audit')
  await sleep(90)
  assert.equal(app.$$('[data-pending] li').length, 50, 'a first visit uses the page size')
  await sleep(200)
  go(app, 'Tokens')
  await sleep(100)
  popTo(app, '/audit?actor=x')
  await sleep(120)
  assert.equal(app.$$('[data-pending] li').length, 3, 'then the last known count')
})

test('polling: about every 5 s, never while hidden, at once when visible again', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('live', 'value', { poll: 5 })])
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/live') ? { body: { data: widgetItem('live', valueCard(1)) } } : incidental(method, path)))
  const polls = () => app.calls.filter((call) => call.path.startsWith('/widgets/live')).length
  assert.equal(polls(), 1)
  await sleep(4200)
  assert.equal(polls(), 1, 'not before 4.5 s')
  await sleep(1600)
  assert.equal(polls(), 2, 'by 5.5 s')
  Object.defineProperty(app.dom.window.document, 'hidden', { value: true, configurable: true })
  app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
  await sleep(6000)
  assert.equal(polls(), 2, 'paused while hidden')
  Object.defineProperty(app.dom.window.document, 'hidden', { value: false, configurable: true })
  app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
  await sleep(100)
  assert.equal(polls(), 3, 'an overdue item refreshes at once')
})

test('a list placeholder has typed bars, per_page rows on a first visit, and the last known count after', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles?') && path.includes('q=next')) return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 600 }
    if (path.startsWith('/resources/articles?')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 300 }
    return incidental(method, path)
  })
  go(app, 'Articles')
  await sleep(150)
  const placeholder = app.$('tbody[data-pending]')
  assert.ok(placeholder, 'a pending region with placeholder rows')
  assert.equal(placeholder.querySelectorAll('tr').length, 25, 'per_page rows on a first visit')
  assert.ok(placeholder.querySelector('.rounded-full'), 'a badge column gets a pill')
  assert.ok(app.$('[aria-label="Next page"]') === null, 'no footer while only placeholders show')
  await sleep(300)
  go(app, 'Dashboard')
  await sleep(100)
  popTo(app, '/resources/articles?q=next')
  await sleep(150)
  assert.equal(app.$$('tbody[data-pending] tr').length, 3, 'the last known count for this resource')
})

test('the edit form\'s placeholder waits like every other, fast and slow', async () => {
  const watch = (window) => {
    window.__shown = false
    window.__bare = false
    window.__observer = new window.MutationObserver(() => {
      if (!window.document) return
      if (window.document.querySelector('[data-pending=shown]')) window.__shown = true
      if ([...window.document.querySelectorAll('main .skeleton')].some((skeleton) => !skeleton.closest('[data-pending]'))) window.__bare = true
    }).observe(window.document, { subtree: true, childList: true, attributes: true })
  }
  const fast = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => (path === '/resources/articles/records/1' ? { ...recordReply(), delay: 10 } : incidental(method, path)), { before: watch })
  assert.ok(fast.$('form'), 'the form loaded')
  assert.equal(fast.dom.window.__bare, false, 'every placeholder is in a pending region')
  assert.equal(fast.dom.window.__shown, false, 'a fast load never shows the placeholder')
  const slow = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => (path === '/resources/articles/records/1' ? { ...recordReply(), delay: 600 } : incidental(method, path)), { before: watch, settle: 300 })
  assert.equal(slow.dom.window.__bare, false)
  assert.ok(slow.$('main [data-pending=shown] .skeleton'), 'a slow load shows it after the delay')
  for (const app of [fast, slow]) app.dom.window.__observer?.disconnect()
})


const slugPattern = '^[\\p{Alphabetic}\\p{N}]+(?:-[\\p{Alphabetic}\\p{N}]+)*$'

test('a refusal with fields lands on the inputs, beside the record message', async () => {
  const schema = manifest({ fields: [field('title', { type: 'string' }, { required: true }), field('status', { type: 'string' })] })
  const app = await mount('/resources/articles/new', schema, () => ({
    status: 403,
    body: { error: { code: 'forbidden', message: "You can't change Status.", fields: { status: ["You can't change this field."] } } },
  }))
  await app.type(app.fieldInput('title'), 'Hi')
  await app.type(app.fieldInput('status'), 'published')
  await app.submit()
  await sleep(100)
  const text = app.dom.window.document.body.textContent
  assert.match(text, /You can't change this field\./)
  assert.match(text, /You can't change Status\./, 'the record message shows beside the field errors')
})

test('server-filled fields never block submit, empty optional inputs are left out, and slugs preview', async () => {
  const schema = manifest({
    fields: [
      field('title', { type: 'string' }, { required: true }),
      field('slug', { type: ['string', 'null'] }, { required: false, slug_from: 'title', server_value: 'slug_from', rules: [{ rule: 'pattern', source: slugPattern, message: 'Letters, digits and single dashes.', portable: true }] }),
      field('author_id', { type: ['integer', 'null'] }, { server_value: 'default_with' }),
      field('summary', { type: 'string' }),
      field('website', { type: 'string' }, { rules: [{ rule: 'url', schemes: ['https'] }] }),
    ],
  })
  const app = await mount('/resources/articles/new', schema, createdAs({ data: { id: 7 } }))
  assert.equal(app.fieldInput('author_id').placeholder ?? '', app.fieldInput('author_id').placeholder)
  assert.equal(app.fieldInput('website').type, 'url')
  for (const [input, expected] of fixture('slugs.json')) {
    await app.type(app.fieldInput('title'), input)
    assert.equal(app.fieldInput('slug').placeholder, expected || 'Automatic', JSON.stringify(input))
  }
  await app.type(app.fieldInput('title'), 'Hello world')
  await app.type(app.fieldInput('slug'), 'a--b')
  app.fieldInput('slug').dispatchEvent(new app.dom.window.Event('focusout', { bubbles: true }))
  await sleep(50)
  await app.submit()
  assert.match(app.dom.window.document.body.textContent, /Letters, digits and single dashes\./)
  assert.equal(app.writes().length, 0, 'a portable pattern is checked in the browser')
  await app.type(app.fieldInput('slug'), '')
  await app.submit()
  assert.deepEqual(app.writes(), [{ method: 'POST', path: '/resources/articles', body: { title: 'Hello world' } }])
})

test('duplicate prefills the create form and counts as unsaved', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { required: true })] })
  const app = await mount('/resources/articles/new?from=3', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/resources/articles/records/3/duplicate' ? { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] } } : createdAs({ data: { id: 9 } })(method))
  await sleep(100)
  assert.equal(app.fieldInput('title').value, 'Original')
  assert.match(app.dom.window.document.body.textContent, /Duplicating Original/)
  assert.match(app.dom.window.document.body.textContent, /Unsaved changes \(1\)/)
})
const forbiddenField = { status: 403, body: { error: { code: 'forbidden', message: "You can't change Title.", fields: { title: ["You can't change this field."] } } } }

test('a write\'s 403 keeps the edit form\'s input and shows its field errors', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') return forbiddenField
    if (path === '/resources/articles/records/1') return recordReply(article({ title: 'Hello' }))
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  await sleep(300)
  assert.ok(app.$('form'), 'the form stays')
  assert.equal(app.fieldInput('title').value, 'Mine', 'with what was typed')
  assert.match(app.$('main').textContent, /You can't change this field\./)
})

test('a write\'s 403 keeps a duplicate\'s input and shows its field errors', async () => {
  const app = await mount('/resources/articles/new?from=3', m9Manifest(), (method, path) => {
    if (method === 'POST') return forbiddenField
    if (path === '/resources/articles/records/3/duplicate') return { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] } }
    return incidental(method, path)
  })
  await sleep(100)
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  await sleep(300)
  assert.ok(app.$('form'), 'the form stays')
  assert.equal(app.fieldInput('title').value, 'Mine', 'with what was typed')
  assert.match(app.$('main').textContent, /You can't change this field\./)
  assert.match(app.$('main').textContent, /Duplicating Original/)
})

test('moving between duplicate sources and a plain create form starts each from its own source, with Back and Forward', async () => {
  const app = await mount('/resources/articles/new', m9Manifest(), (method, path) => {
    if (method === 'POST') return { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Title taken.'] } } } }
    const source = /^\/resources\/articles\/records\/(\d)\/duplicate$/.exec(path)?.[1]
    if (source) return { body: { data: { title: source === '1' ? 'One' : 'Two' }, labels: {}, title: source === '1' ? 'One' : 'Two', omitted: [] } }
    return incidental(method, path)
  }, {
    before: (window) => {
      window.history.pushState(null, '', '/admin/resources/articles/new?from=1')
      window.history.pushState(null, '', '/admin/resources/articles/new?from=2')
    },
  })
  const title = () => app.fieldInput('title')?.value
  const main = () => app.$('main').textContent
  await sleep(100)
  assert.equal(title(), 'Two')
  await app.submit()
  await sleep(150)
  assert.match(main(), /Title taken\./)

  app.dom.window.history.back()
  await sleep(300)
  assert.equal(title(), 'One', 'Back: the first source\'s draft')
  assert.match(main(), /Duplicating One/)
  assert.doesNotMatch(main(), /Title taken\./, 'the other source\'s failure is gone')

  app.dom.window.history.back()
  await sleep(300)
  assert.equal(title(), '', 'Back again: a plain create form')
  assert.doesNotMatch(main(), /Duplicating/)

  app.dom.window.history.forward()
  await sleep(300)
  assert.equal(title(), 'One', 'Forward: the first source again')
  app.dom.window.history.forward()
  await sleep(300)
  assert.equal(title(), 'Two', 'Forward again: the second source')
  assert.match(main(), /Duplicating Two/)
  assert.doesNotMatch(main(), /Title taken\./, 'a failure never outlives its form')
})

test('a create sent from one source and answered after moving to another shows nothing and goes nowhere', async () => {
  for (const outcome of ['refused', 'created']) {
    // Back leads from the first source's form to the second's.
    const app = await mount('/resources/articles/new?from=2', withTrash(m9Manifest()), (method, path) => {
      if (method === 'POST') {
        return outcome === 'refused'
          ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Title taken.'] } } }, delay: 300 }
          : { status: 201, body: { data: article({ id: 7, title: 'One' }), version: 'v1', links: {} }, delay: 300 }
      }
      const source = /^\/resources\/articles\/records\/(\d)\/duplicate$/.exec(path)?.[1]
      if (source) return { body: { data: { title: source === '1' ? 'One' : 'Two' }, labels: {}, title: source === '1' ? 'One' : 'Two', omitted: [] } }
      return incidental(method, path)
    }, { before: (window) => window.history.pushState(null, '', '/admin/resources/articles/new?from=1') })
    await sleep(100)
    assert.equal(app.fieldInput('title').value, 'One')
    await app.submit()
    // Back, while the create is in flight.
    app.dom.window.history.back()
    await sleep(600)
    assert.equal(app.dom.window.location.pathname + app.dom.window.location.search, '/admin/resources/articles/new?from=2', `${outcome}: no navigation`)
    assert.equal(app.fieldInput('title')?.value, 'Two', `${outcome}: the new source's form`)
    assert.doesNotMatch(app.$('main').textContent, /Title taken\.|The given data was invalid\./, `${outcome}: without the earlier form's refusal`)
  }
})

test('a write\'s 403 re-reads in place once, and a 403 to that re-read takes the bounded denial path', async () => {
  let denied = false
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') {
      denied = true
      return forbiddenField
    }
    if (path === '/resources/articles/records/1') return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'Not yours.' } } } : recordReply()
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith('/resources/articles/records/1')).length
  await app.type(app.fieldInput('title'), 'Mine')
  const probe = cache.startWrite('probe')
  const before = reads()
  await app.submit()
  await sleep(400)
  assert.equal(reads(), before + 1, 'one in-place re-read of the record')
  assert.equal(cache.writeCurrent(probe, []), false, 'its 403 is a denial: a new generation')
  assert.ok(cache.errorStatuses().some(([key, status]) => key[0] === 'record' && status === 403), 'the record shows its denial')
  assert.match(app.$('main').textContent, /Not yours\./)
  await sleep(400)
  assert.equal(reads(), before + 1, 'bounded: the denied read is not asked again')
})

test('computed options load into a select and a multi-select at their final height', async () => {
  const schema = withAction(m10Manifest(), actionEntry({
    name: 'reparse', label: 'Reparse', side_effect: 'mutating', target: 'standalone', placement: ['index'],
    input_schema: { type: 'object', properties: { parser: { type: 'string', title: 'Parser', 'x-admin': { options: 'computed' } }, extra: { type: 'array', title: 'Extra', items: { type: 'string' }, 'x-admin': { options: 'computed' } } }, required: ['parser'] },
  }))
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/actions/reparse/options/')) return { body: { data: [{ value: 'a', label: 'Alpha' }, { value: 'b', label: 'Beta' }] }, delay: 200 }
    if (method === 'POST') return { body: completed({ message: 'Done.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await app.click(app.$('main button[aria-label="More"]'))
  app.$$('[role=menuitem]').find((item) => item.textContent === 'Reparse').click()
  await sleep(30)
  const loading = [app.fieldInput('Parser'), app.fieldInput('Extra')]
  assert.ok(loading.every((input) => input?.tagName === 'SELECT'), 'selects while loading')
  const classes = loading.map((input) => input.className)
  await sleep(300)
  const parser = app.fieldInput('Parser')
  const extra = app.fieldInput('Extra')
  assert.deepEqual([parser.className, extra.className], classes, 'the same box once loaded')
  assert.equal(extra.multiple, true)
  assert.deepEqual([...parser.options].map((option) => option.textContent), ['Choose…', 'Alpha', 'Beta'])
  assert.ok(app.calls.some((call) => call.path === '/resources/articles/actions/reparse/options/parser'))
  parser.value = 'b'
  parser.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  extra.options[0].selected = true
  extra.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
  await app.submit()
  assert.deepEqual(app.writes().at(-1).body, { target_ids: [], input: { parser: 'b', extra: ['a'] } })
})

test('a many tab placeholder is a pending region', async () => {
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return { ...topicsPage([{ id: 1, name: 'One' }]), delay: 400 }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  }, { settle: 150 })
  const skeletons = app.$$('main .skeleton')
  assert.ok(skeletons.length > 0 && skeletons.every((skeleton) => skeleton.closest('[data-pending]')), 'placeholders in a pending region')
  await sleep(400)
  assert.match(app.$('main tbody').textContent, /One/)
})

test('has / has_none in FilterBar use the picker with purpose=display and become chips [trim-1]', async () => {
  const app = await mount('/resources/articles', m16Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 3, label: 'rust' }, { value: 7, label: 'go' }] } }
    return { body: { data: [m16Article()], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: { tags: { 3: 'rust', 7: 'go' } } } }
  })
  await addFilter(app, 'tags')
  await sleep(300)
  const options = app.calls.find((call) => call.path.startsWith('/resources/articles/options'))
  assert.ok(options, 'the picker reads options')
  const params = new URLSearchParams(options.path.split('?')[1])
  assert.equal(params.get('field'), 'tags')
  assert.equal(params.get('purpose'), 'display')
  assert.deepEqual([...filterPanel(app).querySelectorAll('[data-mode-switch] button')].map((button) => button.textContent), ['has any of', 'has none of'])
  for (const box of filterPanel(app).querySelectorAll('input[type=checkbox]')) await app.click(box)
  assert.match(app.dom.window.location.search, /filter%5Btags%5D%5Bhas%5D=3%2C7/)
  assert.match(app.$('[data-chip=tags]').getAttribute('aria-label'), /tags has any of rust, go/)
  await press(app, 'Escape')
  await app.click(app.$('[data-chip=tags] button[aria-label$="Condition of tags"]'))
  await app.click(app.$$('[role=menu] [role=menuitem]').find((item) => item.textContent === 'has none of'))
  assert.match(app.dom.window.location.search, /filter%5Btags%5D%5Bhas_none%5D=3%2C7/)
  assert.match(app.$('[data-chip=tags]').getAttribute('aria-label'), /tags has none of rust, go/)
})

test('the editor starts from selected, locks the other visible keys, adds from purpose=set, and submits the delta', async () => {
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 7, label: 'go' }, { value: 11, label: 'new' }] } }
    if (method === 'PATCH') return { body: { data: m16Article({ tags: [3, 9, 11] }), version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  await sleep(300)
  const options = app.calls.find((call) => call.path.startsWith('/resources/articles/options?field=tags'))
  assert.ok(options, 'the editor reads options')
  const params = new URLSearchParams(options.path.split('?')[1])
  assert.equal(params.get('field'), 'tags')
  assert.equal(params.get('purpose'), 'set')
  assert.equal(params.get('limit'), '50')
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'go'])
  const locked = tagChips(app).find((chip) => chip.textContent === 'ops')
  assert.equal(locked.getAttribute('title'), "You can't change this link", 'a visible key outside selected is locked')
  assert.ok(locked.querySelector('button') === null, 'and has no remove button')
  // Removing a key and adding it back is no change: the field is omitted.
  await app.click(app.$('[data-field=tags] button[aria-label="Remove go"]'))
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust'])
  await pick(app, 7)
  assert.doesNotMatch(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes/, 'back to the snapshot')
  // Then the real change: remove go, add new.
  await app.click(app.$('[data-field=tags] button[aria-label="Remove go"]'))
  await pick(app, 11)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'new'])
  assert.match(app.$('[role=region][aria-label=Save]').textContent, /Unsaved changes \(1\)/)
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body, { tags: { add: [11], remove: [7] } }, 'add = chosen − snapshot, remove = snapshot − chosen; the locked key is never sent')
})

test('the editor shows every selected and locked chip, past eight, each selected one removable', async () => {
  const keys = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return incidental(method, path)
    if (method === 'PATCH') return { body: { data: m16Article({ tags: keys.slice(1, 10) }), version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return m16Record({ tags: keys }, { labels: { tags: {} }, relations: sidecar({ selected: keys.slice(1) }) })
    return incidental(method, path)
  })
  await sleep(300)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), keys.map(String), 'one locked chip, then the ten selected ones')
  assert.doesNotMatch(app.$('[data-field=tags] [data-chips]').textContent, /\+\d/, 'no "+N" hides a removable chip')
  assert.equal(app.$$('[data-field=tags] [data-chip] button').length, 10)
  await app.click(app.$('[data-field=tags] button[aria-label="Remove 11"]'))
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body, { tags: { remove: [11] } }, 'the eleventh key is removable')
})

test('a save without a change to the many field omits it', async () => {
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return incidental(method, path)
    if (method === 'PATCH') return { body: { data: m16Article({ title: 'New title', tags: [3, 7, 9] }), version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'New title')
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body, { title: 'New title' })
})

test('the create form adds from purpose=create and sends only add', async () => {
  const app = await mount('/resources/articles/new', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 3, label: 'rust' }] } }
    if (method === 'POST') return { status: 201, body: { data: m16Article({ id: 2, tags: [3] }), version: 'v1', links: {} } }
    return incidental(method, path)
  })
  await sleep(300)
  const options = app.calls.find((call) => call.path.startsWith('/resources/articles/options?field=tags'))
  assert.equal(new URLSearchParams(options.path.split('?')[1]).get('purpose'), 'create')
  await app.type(app.fieldInput('title'), 'Fresh')
  await pick(app, 3)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['rust'])
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body.tags, { add: [3] }, 'a new record has nothing to remove')
})

test('a create form whose links wait for approval offers no picker and says what to do', async () => {
  const schema = m16WriteManifest()
  const tags = schema.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'tags')
  tags['x-admin'].create_schema.properties = {}
  const app = await mount('/resources/articles/new', schema, (method, path) => {
    if (method === 'POST') return { status: 201, body: { data: m16Article({ id: 2, tags: [] }), version: 'v1', links: {} } }
    return incidental(method, path)
  })
  await sleep(100)
  const shown = app.$('[data-field=tags]')
  assert.match(shown.textContent, /need approval\. Create the record first/)
  assert.ok(!shown.querySelector('select, input'), 'nothing to pick')
  assert.equal(app.calls.filter((call) => call.path.includes('/options?field=tags')).length, 0)
  await app.type(app.fieldInput('title'), 'Fresh')
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body, { title: 'Fresh' })
})

test('a picker with a purpose ignores its placeholder: no @attach, no chip', async () => {
  const rows = [{ id: 1, name: 'One' }]
  const api = (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 5, label: 'Five' }] } }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  }
  const watch = (app) => {
    const errors = []
    app.dom.window.addEventListener('error', (event) => errors.push(event.message))
    return errors
  }
  const tab = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), api)
  const tabErrors = watch(tab)
  await tab.click(tab.button('Attach'))
  await sleep(300)
  const select = tab.$('main select')
  select.value = ''
  select.dispatchEvent(new tab.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
  assert.deepEqual(tabErrors, [], 'choosing the placeholder throws nothing')
  assert.deepEqual(tab.writes(), [], 'and sends no @attach')
  assert.ok(tab.$('main select'), 'the picker stays')
  const form = await mount('/resources/articles/records/1/edit', m16WriteManifest(), api)
  const formErrors = watch(form)
  await sleep(300)
  await pick(form, '')
  assert.deepEqual(formErrors, [], 'the editor throws nothing either')
  assert.deepEqual(tagChips(form).map((chip) => chip.textContent), ['ops', 'rust', 'go'], 'and adds no chip')
  assert.doesNotMatch(form.$('[role=region][aria-label=Save]')?.textContent ?? '', /Unsaved/)
})

test('the edit form keeps the relations and labels it started from while the record revalidates', async () => {
  let reads = 0
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return incidental(method, path)
    if (path === '/resources/articles/records/1') {
      reads += 1
      return reads === 1 ? editableRecord() : m16Record({ tags: [3, 7, 9] }, { version: 'v2', labels: { tags: { 3: 'RUST', 7: 'GO', 9: 'OPS' } }, relations: sidecar({ selected: [3] }) })
    }
    return incidental(method, path)
  })
  await sleep(300)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'go'])
  await cacheApi(app).invalidate({ kind: 'record', resource: 'articles' })
  await sleep(100)
  assert.ok(reads >= 2, 'the record read again')
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'go'], 'the chips of the form\'s start')
  assert.ok(app.$('[data-field=tags] button[aria-label="Remove go"]'), 'go stays removable')
})

test('Reload after a 409 takes the newer record\'s relations and labels', async () => {
  let patches = 0
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return incidental(method, path)
    if (method === 'PATCH') {
      patches += 1
      return { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } }
    }
    if (path === '/resources/articles/records/1') return patches === 0 ? editableRecord() : m16Record({ tags: [3, 9] }, { version: 'v2', labels: { tags: { 3: 'RUST', 9: 'OPS' } }, relations: sidecar({ selected: [3] }) })
    return incidental(method, path)
  })
  await sleep(300)
  await app.click(app.$('[data-field=tags] button[aria-label="Remove go"]'))
  await app.submit()
  await sleep(100)
  await app.click(app.button('Reload'))
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['OPS', 'RUST'], 'the newer record\'s keys, labels and selected')
  assert.ok(app.$('[data-field=tags] button[aria-label="Remove OPS"]') === null, 'OPS is locked: it is not in the newer selected')
})

test('read-only chips on the edit form say "and more" when the record cut the field', async () => {
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path === '/resources/articles/records/1') return m16Record({ tags: [3, 7] }, { labels: { tags: { 3: 'rust', 7: 'go' } }, truncated: ['tags'], relations: { tags: { can_edit: false, can_attach: false, can_detach: false, approval: null } } })
    return incidental(method, path)
  })
  await sleep(300)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['rust', 'go'])
  assert.match(app.$('[data-field=tags] [data-chips]').textContent, /and more/)
})

test('the create form\'s picker drops an options reply that lands after the session changed', async () => {
  // The create form stays mounted across an identity change (it reads no record), and so does its picker.
  const app = await mount('/resources/articles/new', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 5, label: 'stale-option' }] }, delay: 200 }
    return incidental(method, path)
  }, { settle: 0 })
  const asked = () => app.calls.some((call) => call.path.startsWith('/resources/articles/options'))
  for (let waited = 0; !asked() && waited < 2000; waited += 5) await sleep(5)
  assert.ok(asked(), 'the options were asked for')
  cacheApi(app).setSession('another-session')
  await sleep(400)
  assert.ok(app.$('[data-field=tags] select'), 'the picker is still there')
  assert.doesNotMatch(app.$('[data-field=tags] select').textContent, /stale-option/)
})

test('after Reload, the record\'s labels win over the picker\'s for the same key', async () => {
  let patches = 0
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 11, label: 'new' }] } }
    if (method === 'PATCH') {
      patches += 1
      return { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } }
    }
    if (path === '/resources/articles/records/1') return patches === 0 ? editableRecord() : m16Record({ tags: [3, 9, 11] }, { version: 'v2', labels: { tags: { 3: 'rust', 9: 'ops', 11: 'Renamed' } }, relations: sidecar({ selected: [3, 11] }) })
    return incidental(method, path)
  })
  await sleep(300)
  await pick(app, 11)
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'go', 'new'], 'the picked key by the picker\'s label')
  await app.submit()
  await sleep(100)
  await app.click(app.button('Reload'))
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['ops', 'rust', 'Renamed'], 'the newer record\'s label for 11')
})

// --- The write pipeline's receipts --------------------------------------------------------------

test('a save whose record the actor can no longer view leaves the record, stores nothing of it, and says so', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  let saved = false
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
    if (method === 'PATCH') {
      saved = true
      return { body: { saved: true, id: null, data: null } }
    }
    if (path.startsWith('/resources/articles/records/1')) {
      return saved ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : { body: { data: { id: 1, title: 'Old' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    }
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Away')
  await app.submit()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'back to the list, never to the record')
  const text = app.dom.window.document.body.textContent
  assert.match(text, /Saved\. You can no longer view this record\./)
  assert.doesNotMatch(text, /Changes saved/)
  assert.doesNotMatch(app.dom.window.__backroomCache.dump(), /Away/, 'nothing of the reply is stored')
})

test('the receipt revokes the record under the route spelling and the canonical one', async () => {
  const schema = manifest({ fields: [field('id', { type: 'string' }, { writable: false }), field('title', { type: 'string' })] })
  const upper = '0F8FAD5B-D9CB-469F-A165-70867728950E'
  const lower = upper.toLowerCase()
  let saved = false
  const app = await mount(`/resources/articles/records/${upper}/edit`, schema, (method, path) => {
    if (method === 'PATCH') {
      saved = true
      return { body: { saved: true, id: null, data: null } }
    }
    if (path.toLowerCase().startsWith(`/resources/articles/records/${lower}`)) {
      return saved ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : { body: { data: { id: lower, title: 'Old' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    }
    return incidental(method, path)
  })
  const cache = app.dom.window.__backroomCache
  await cache.load(['record', 'articles', lower, ''], `/resources/articles/records/${lower}`)
  assert.ok(cache.peek(['record', 'articles', upper, '']), 'the form read the route spelling')
  assert.ok(cache.peek(['record', 'articles', lower, '']), 'and the canonical spelling is cached')
  await app.type(app.fieldInput('title'), 'Away')
  await app.submit()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
  assert.equal(cache.peek(['record', 'articles', upper, '']), null, 'the route spelling is gone')
  assert.equal(cache.peek(['record', 'articles', lower, '']), null, 'the canonical spelling is gone')
})

test('the condition fixture holds in when.ts as in Rust', async () => {
  const app = await mount('/resources/articles', manifest({ fields: [field('id', { type: 'integer' })] }), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const { holds } = app.dom.window.__backroomWhen
  const { controllers, cases } = fixture('conditions.json')
  assert.ok(cases.length >= 30)
  for (const entry of cases) assert.equal(holds(entry.clause, (name) => controllers[name], { ...entry.defaults, ...entry.row }), entry.expect, entry.name)
})

test('the Markdown fixture renders in the form preview, in a box that keeps its height [trim-3]', async () => {
  const cases = markdownCases()
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: markdownFields(cases) }), (method, path) => (path.startsWith('/resources/articles/records/1') ? { body: method === 'PATCH' ? written(markdownRecord(cases)) : record(markdownRecord(cases)) } : incidental(method, path)))
  const box = group(app, 'md0').querySelector('.h-48')
  assert.equal(group(app, 'md0').getAttribute('role'), 'group', 'a composite editor is a labelled group')
  assert.equal(box.querySelector('textarea').value, cases[0].source)
  for (const [index] of cases.entries()) [...group(app, `md${index}`).querySelectorAll('[role=tab]')].find((tab) => tab.textContent === 'Preview').click()
  await sleep(100)
  cases.forEach((entry, index) => assertRendered(group(app, `md${index}`), entry, index))
  assert.equal(group(app, 'md0').querySelector('.h-48'), box, 'Preview renders into the same box')
  await app.click([...group(app, 'md0').querySelectorAll('[role=tab]')].find((tab) => tab.textContent === 'Write'))
  await app.type(group(app, 'md0').querySelector('textarea'), '**new**')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { md0: '**new**' })
})

test('each editor round-trips its value on create (tags, multi-select, key-value [trim-1], struct, repeater [trim-2])', async () => {
  const app = await mount('/resources/articles/new', manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), ...Object.values(shapes)] }), createdAs({ data: { id: 7 } }))
  const window = app.dom.window
  // Tags: Enter, comma and blur add; a duplicate is dropped; Backspace on an empty input removes the last.
  const tag = group(app, 'labels').querySelector('input')
  for (const [text, key] of [['a', 'Enter'], ['b', ','], ['a', 'Enter']]) {
    await typeIn(app, tag, text)
    await keydown(window, tag, key)
  }
  await typeIn(app, tag, 'c')
  tag.dispatchEvent(new window.FocusEvent('focusout', { bubbles: true }))
  await sleep(30)
  assert.deepEqual(app.$$('[data-field=labels] [data-chip]').map((chip) => chip.textContent), ['a', 'b', 'c'])
  assert.equal(tag.disabled, true, 'at maxItems the input is disabled')
  assert.equal(tag.placeholder, 'At most 3')
  await keydown(window, tag, 'Backspace')
  assert.equal(tag.disabled, false)
  await app.click(group(app, 'labels').querySelector('button[aria-label="Remove a"]'))
  // Multi-select: in the field's option order, whatever the click order; at the cap the rest are disabled.
  const boxes = [...group(app, 'channels').querySelectorAll('input[type=checkbox]')]
  assert.deepEqual([...group(app, 'channels').querySelectorAll('label')].map((label) => label.textContent), ['Web shop', 'Shop'])
  await app.click(boxes[1])
  await app.click(boxes[0])
  // Key-value: duplicate keys are refused before anything is sent.
  await app.click(buttonIn(app, group(app, 'attributes'), 'Add row'))
  await app.click(buttonIn(app, group(app, 'attributes'), 'Add row'))
  const keys = () => [...group(app, 'attributes').querySelectorAll('input[aria-label=Key]')]
  const cells = () => [...group(app, 'attributes').querySelectorAll('input[aria-label=Value]')]
  await typeIn(app, keys()[0], 'a')
  await typeIn(app, cells()[0], '1')
  await typeIn(app, keys()[1], 'a')
  assert.match(group(app, 'attributes').textContent, /Duplicate key/)
  // Struct: "Not set" with Add; its leaves use the form's controls, and their descriptions show.
  assert.match(group(app, 'seo').textContent, /Not set/)
  await app.click(buttonIn(app, group(app, 'seo'), 'Add'))
  assert.match(group(app, 'seo').textContent, /Shown in search results\./, 'a shape leaf keeps its description')
  await typeIn(app, group(app, 'seo').querySelector('[data-path=title] input'), 'Hi')
  const keyword = group(app, 'seo').querySelector('[data-path=keywords] input')
  await typeIn(app, keyword, 'x')
  await keydown(window, keyword, 'Enter')
  // Repeater: add, move, remove.
  for (const sku of ['A', 'B']) {
    await app.click(buttonIn(app, group(app, 'variants'), 'Add item'))
    const items = group(app, 'variants').querySelectorAll('fieldset[data-path]')
    await typeIn(app, items[items.length - 1].querySelector('[data-path=sku] input'), sku)
  }
  await moveItem(app, group(app, 'variants').querySelectorAll('fieldset[data-path]')[1], 'Move up')
  assert.deepEqual([...group(app, 'variants').querySelectorAll('[data-path=sku] input')].map((input) => input.value), ['B', 'A'])
  await app.click(group(app, 'variants').querySelectorAll('button[aria-label="Remove item"]')[0])
  await app.submit()
  assert.equal(app.writes().length, 0, 'a duplicate key blocks submit')
  await typeIn(app, keys()[1], 'b')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, {
    labels: ['b'],
    channels: ['web', 'shop'],
    attributes: { a: '1', b: '' },
    seo: { title: 'Hi', keywords: ['x'] },
    variants: [{ sku: 'A' }],
  })
})
const buttonIn = (app, scope, text) => [...scope.querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === text)

test('null versus empty: the last chip, row or item sends []/{}, Clear sends null, untouched null stays out', async () => {
  const record = { id: 1, labels: ['a'], channels: [], attributes: { k: 'v' }, seo: { title: 'T' }, variants: [{ sku: 'A' }] }
  const fields = [field('id', { type: 'integer' }, { writable: false }), ...Object.values(shapes), field('spare', { type: ['array', 'null'], items: { type: 'string' } }, { kind: 'tags' })]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  assert.equal(buttonIn(app, group(app, 'channels'), 'Clear'), undefined, 'a non-null field has no Clear')
  await app.click(group(app, 'labels').querySelector('button[aria-label="Remove a"]'))
  await app.click(group(app, 'attributes').querySelector('button[aria-label="Remove row"]'))
  await app.click(group(app, 'variants').querySelector('button[aria-label="Remove item"]'))
  await app.click(buttonIn(app, group(app, 'seo'), 'Clear'))
  assert.match(group(app, 'seo').textContent, /Not set/)
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { labels: [], attributes: {}, seo: null, variants: [] })
})

// Clear resets a key-value editor's rows and their errors.
test('Clear on a key-value field drops its rows and their errors, and sends null', async () => {
  const record = { id: 1, attributes: { k: 'v' } }
  const fields = [field('id', { type: 'integer' }, { writable: false }), shapes.attributes]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  await app.click(buttonIn(app, group(app, 'attributes'), 'Add row'))
  await app.type(group(app, 'attributes').querySelectorAll('input[aria-label=Key]')[1], 'k')
  assert.match(group(app, 'attributes').textContent, /Duplicate key/)
  await app.click(buttonIn(app, group(app, 'attributes'), 'Clear'))
  assert.equal(group(app, 'attributes').querySelectorAll('input[aria-label=Key]').length, 0, 'no rows')
  assert.doesNotMatch(group(app, 'attributes').textContent, /Duplicate key/, 'no row errors')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { attributes: null })
})

// A numeric map's value inputs step by 1 for integers and freely for floats.
test('a numeric key-value map steps by 1 for integers and by any for floats', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('weights', { type: ['object', 'null'], additionalProperties: { type: 'number' } }, { kind: 'key_value' }),
    field('counts', { type: ['object', 'null'], additionalProperties: { type: 'integer' } }, { kind: 'key_value' }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  for (const name of ['weights', 'counts']) await app.click(buttonIn(app, group(app, name), 'Add row'))
  const valueInput = (name) => group(app, name).querySelector('input[aria-label=Value]')
  assert.equal(valueInput('weights').getAttribute('step'), 'any', 'an f64 map takes 0.25')
  assert.equal(valueInput('counts').getAttribute('step'), '1')
})

const conditionFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }),
  field('gift', { type: 'boolean' }),
  field('gift_message', { type: ['string', 'null'], description: 'Only used when Gift is Yes. Cleared when it stops being used.' }, { visible_when: { op: 'eq', col: 'gift', val: true }, clear_when_hidden: true, help: 'A short note.' }),
  field('status', { type: 'string', enum: ['pending', 'refunded'], default: 'pending' }),
  field('refund_reason', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'status', val: 'refunded' }, required_when_visible: true }),
  field('vip', { type: ['boolean', 'null'], default: true }, { writable: false, writable_on_create: false }),
  field('vip_note', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'vip', val: true } }),
  field('maybe', { type: ['boolean', 'null'] }),
  field('maybe_note', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'maybe', val: true } }),
  field('extra', { type: ['object', 'null'] }, { raw_json: true, visible_when: { op: 'eq', col: 'gift', val: true }, required_when_visible: true }),
]
const shownFields = (app) => app.$$('form [data-field]').map((element) => element.dataset.field)

test('on create the evaluation row is the sent body plus declared defaults; hidden fields are never sent', async () => {
  const app = await mount('/resources/articles/new', manifest({ fields: conditionFields() }), createdAs({ data: { id: 7 } }))
  const window = app.dom.window
  // First paint: `vip` (read-only, default true) shows its note; an untouched `maybe` (no default) hides its.
  assert.deepEqual(shownFields(app), ['title', 'gift', 'status', 'vip_note', 'maybe'])
  await app.type(app.fieldInput('title'), 'T')
  await app.click(group(app, 'gift').querySelector('input'))
  assert.ok(shownFields(app).includes('gift_message'))
  assert.match(group(app, 'gift_message').textContent, /A short note\./, 'the author help shows')
  assert.doesNotMatch(group(app, 'gift_message').textContent, /Only used when/, 'never the generated sentence')
  await app.type(app.fieldInput('gift_message'), 'Happy birthday')
  await app.click(group(app, 'gift').querySelector('input'))
  assert.ok(!shownFields(app).includes('gift_message'), 'hidden again')
  await choose(app, app.fieldInput('status'), '1')
  assert.match(group(app, 'refund_reason').textContent, /\*/, 'required while shown')
  await app.submit()
  assert.equal(app.writes().length, 0)
  assert.match(group(app, 'refund_reason').textContent, /This field is required\./)
  await app.type(app.fieldInput('refund_reason'), 'Broken')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { title: 'T', gift: false, status: 'refunded', refund_reason: 'Broken' }, 'the boolean controller is always sent; the hidden message never is')
})

test('an untouched nullable boolean controller is left out, and a gift form sends false', async () => {
  const fields = conditionFields().filter((candidate) => !['extra', 'refund_reason'].includes(candidate['x-admin'].name))
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  await app.type(app.fieldInput('title'), 'T')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { title: 'T', gift: false, status: 'pending' })
})

// The evaluation row is built from the body submit sends, overlaid on the
// declared defaults; a cleared controller with a declared default is sent as "" (the kernel would
// apply the default to an omitted one), and an untouched `Option<bool>` controller is omitted.
test('a cleared controller with a declared default is sent as "", and its dependent follows the body', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('code', { type: 'string', default: 'abc' }),
    field('code_note', { type: ['string', 'null'] }, { visible_when: { op: 'is_null', col: 'code', is_null: false }, required_when_visible: true }),
    field('plain', { type: ['string', 'null'] }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  assert.ok(shownFields(app).includes('code_note'), 'the default is set: the note shows')
  await app.type(app.fieldInput('title'), 'T')
  await app.type(app.fieldInput('code'), '')
  assert.ok(!shownFields(app).includes('code_note'), 'cleared: the note hides')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { title: 'T', code: '' }, 'the body says what the row says; a blank field with no default stays out')
})

test('an untouched Option<bool> controller with a true default is left out, and its dependent shows', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('notify', { type: ['boolean', 'null'], default: true }),
    field('notify_note', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'notify', val: true } }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  assert.ok(shownFields(app).includes('notify_note'), 'it evaluates to its default')
  await app.type(app.fieldInput('title'), 'T')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { title: 'T' }, 'omitted, so the kernel applies the same default')
})

test('required-when-visible blocks on first paint on edit, and a raw-JSON dependent with null or "" is empty', async () => {
  const record = { id: 1, title: 'T', gift: true, gift_message: 'hi', status: 'refunded', refund_reason: null, vip: null, maybe: null, extra: { a: 1 } }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: conditionFields() }), (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  assert.match(group(app, 'refund_reason').textContent, /\*/)
  await app.type(app.fieldInput('title'), 'Changed')
  await app.submit()
  assert.equal(app.writes().length, 0, 'the stored empty reason blocks the save')
  await app.type(app.fieldInput('refund_reason'), 'Late')
  for (const draft of ['null', '""']) {
    await app.type(app.fieldInput('extra'), draft)
    await app.submit()
    assert.equal(app.writes().length, 0, `extra = ${draft}`)
    assert.match(group(app, 'extra').textContent, /This field is required\./)
  }
  await app.type(app.fieldInput('extra'), '{"a": 2}')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { title: 'Changed', refund_reason: 'Late', extra: { a: 2 } })
})

test('a 422 in an inactive tab opens it, badges it, and the summary focuses the input; a moved item carries its error', async () => {
  const record = { id: 1, name: 'Lamp', gift: false, gift_message: null, variants: [{ sku: 'A' }, { sku: 'B' }, { sku: 'C' }], cost: 1, active: true }
  const app = await mount('/resources/articles/records/1/edit', tabbed(), (method, path) =>
    method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { variants: ['1 problem in this field.'] }, paths: [{ field: 'variants', path: [2, 'sku'], message: 'Too long.' }] } } }
      : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const panelOf = (name) => group(app, name).closest('[hidden], form')
  assert.ok(app.$('form').closest('.max-w-6xl'), 'a wide form')
  assert.equal(panelOf('variants').hidden, true, 'the second tab starts hidden, and stays mounted')
  assert.ok(group(app, 'active').closest('[hidden]') === null, 'the aside shows on every tab')
  assert.ok(group(app, 'active').className.includes('col-span-full'))
  assert.ok(group(app, 'name').parentElement.className.includes('sm:grid-cols-3'))
  assert.equal(group(app, 'cost').closest('details').open, false, 'a collapsed panel')
  assert.match(group(app, 'cost').closest('details').textContent, /Not shown to customers\./)
  await app.type(app.fieldInput('name'), 'Lamp 2')
  await app.submit()
  await sleep(100)
  assert.equal(panelOf('variants').hidden, false, 'the tab of the first error opened')
  const trigger = app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('More'))
  assert.equal(trigger.textContent, 'More1')
  const entry = app.$$('li').find((item) => item.textContent.includes('›'))
  assert.equal(entry.textContent, 'variants › #3 › SKU: Too long.')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('Main')))
  assert.equal(panelOf('variants').hidden, true)
  await app.click(entry.querySelector('button'))
  await sleep(50)
  assert.equal(panelOf('variants').hidden, false, 'the summary switched tabs')
  const items = () => [...group(app, 'variants').querySelectorAll('fieldset[data-path]')]
  assert.equal(app.dom.window.document.activeElement, items()[2].querySelector('[data-path=sku] input'))
  assert.match(items()[2].textContent, /Too long\./)
  await moveItem(app, items()[2], 'Move up')
  assert.match(items()[1].textContent, /Too long\./, 'the error moved with its item')
  assert.doesNotMatch(items()[2].textContent, /Too long\./)
  // The summary, its focus and the tab badge follow the move, and the edit.
  const summary = () => app.$$('li').find((item) => item.textContent.includes('›'))
  assert.equal(summary()?.textContent, 'variants › #2 › SKU: Too long.', 'the summary follows the move')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('Main')))
  await app.click(summary().querySelector('button'))
  await sleep(50)
  assert.equal(panelOf('variants').hidden, false)
  assert.equal(app.dom.window.document.activeElement, items()[1].querySelector('[data-path=sku] input'), 'focus lands in the moved item')
  await app.type(items()[1].querySelector('[data-path=sku] input'), 'C2')
  assert.doesNotMatch(items()[1].textContent, /Too long\./, 'editing the item clears its error')
  assert.equal(summary(), undefined, 'and its summary entry')
  assert.equal(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('More')).textContent, 'More', 'and its badge')
})

test('a create prefilled by ?fill and then cleared evaluates as the body it sends', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('code', { type: 'string' }),
    field('code_note', { type: ['string', 'null'] }, { visible_when: { op: 'is_null', col: 'code', is_null: false }, required_when_visible: true }),
  ]
  const app = await mount('/resources/articles/new?fill[code]=x', manifest({ fields }), createdAs({ data: { id: 7 } }))
  assert.ok(shownFields(app).includes('code_note'), 'prefilled: the note shows')
  await app.type(app.fieldInput('title'), 'T')
  await app.type(app.fieldInput('code'), '')
  assert.ok(!shownFields(app).includes('code_note'), 'cleared: the body has no code, so the note hides')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { title: 'T' })
})

test('typing in a rejected repeater item keeps focus there while other fields still have errors', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), shapes.variants, field('title', { type: 'string' })]
  const record = { id: 1, variants: [{ sku: 'A' }], title: 'T' }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), rejected({ variants: ['1 problem in this field.'], title: ['Bad.'] }, [{ field: 'variants', path: [0, 'sku'], message: 'Too long.' }], record))
  await app.type(app.fieldInput('title'), 'T2')
  await app.submit()
  await sleep(100)
  const sku = group(app, 'variants').querySelector('[data-path=sku] input')
  assert.ok(app.dom.window.document.activeElement === sku, 'the first error is focused')
  await app.type(sku, 'A2')
  await sleep(100)
  assert.equal(app.dom.window.document.activeElement, group(app, 'variants').querySelector('[data-path=sku] input'), 'focus stays where the user types')
})

test('a moved item keeps its error when its repeater is hidden and shown again', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('flag', { type: 'boolean' }),
    { ...shapes.variants, 'x-admin': { ...shapes.variants['x-admin'], visible_when: { op: 'eq', col: 'flag', val: true } } },
  ]
  const record = { id: 1, title: 'T', flag: true, variants: [{ sku: 'A' }, { sku: 'B' }] }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), rejected({ variants: ['1 problem in this field.'] }, [{ field: 'variants', path: [1, 'sku'], message: 'Too long.' }], record))
  await app.type(app.fieldInput('title'), 'T2')
  await app.submit()
  await sleep(100)
  const items = () => [...group(app, 'variants').querySelectorAll('fieldset[data-path]')]
  await moveItem(app, items()[1], 'Move up')
  assert.match(items()[0].textContent, /Too long\./)
  await app.click(group(app, 'flag').querySelector('input'))
  assert.equal(group(app, 'variants'), undefined, 'hidden')
  await app.click(group(app, 'flag').querySelector('input'))
  assert.match(items()[0].textContent, /Too long\./, 'the error is still on the moved item')
  assert.doesNotMatch(items()[1].textContent, /Too long\./)
  assert.equal(app.$$('li').find((item) => item.textContent.includes('›'))?.textContent, 'variants › #1 › SKU: Too long.')
})

test('a collapsed panel a 422 opened stays open while its error is fixed', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    { ...shapes.variants, 'x-admin': { ...shapes.variants['x-admin'], panel: 'Extra' } },
  ] })
  schema.resources[0].layout = { tabs: [], panels: [{ name: 'Extra', tab: null, columns: 2, aside: false, collapsed: true, description: null }], wide: false }
  const record = { id: 1, title: 'T', variants: [{ sku: 'A' }] }
  const app = await mount('/resources/articles/records/1/edit', schema, rejected({ variants: ['1 problem in this field.'] }, [{ field: 'variants', path: [0, 'sku'], message: 'Too long.' }], record))
  const details = () => group(app, 'variants').closest('details')
  assert.equal(details().open, false)
  await app.type(app.fieldInput('title'), 'T2')
  await app.submit()
  await sleep(100)
  assert.equal(details().open, true, 'the 422 opened it')
  await app.type(group(app, 'variants').querySelector('[data-path=sku] input'), 'A2')
  assert.equal(details().open, true, 'fixing the error leaves it open')
})

test("Clear drops a shaped field's nested errors from the summary too", async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), shapes.attributes, shapes.variants]
  const record = { id: 1, title: 'T', attributes: { k: 'v' }, variants: [{ sku: 'A' }] }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), rejected(
    { attributes: ['1 problem in this field.'], variants: ['1 problem in this field.'] },
    [{ field: 'attributes', path: ['k'], message: 'Too long.' }, { field: 'variants', path: [0, 'sku'], message: 'Too long.' }],
    record,
  ))
  await app.type(app.fieldInput('title'), 'T2')
  await app.submit()
  await sleep(100)
  const entries = () => app.$$('li').filter((item) => item.textContent.includes('›')).map((item) => item.textContent.split(' ›')[0])
  assert.deepEqual(entries(), ['attributes', 'variants'])
  await app.click(buttonIn(app, group(app, 'attributes'), 'Clear'))
  await app.click(buttonIn(app, group(app, 'variants'), 'Clear'))
  assert.deepEqual(entries(), [], 'no stale entries after Clear')
})

// A field whose `tab` is unset (an older or hand-written manifest) and whose panel
// is on the second tab shows there, in the form, its `422` routing and badge, and the detail page.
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

test('a field in a second-tab panel with no tab of its own is on that tab, with its 422', async () => {
  const record = { id: 1, name: 'Shelf', cost: 1 }
  const app = await mount('/resources/articles/records/1/edit', shelf(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { cost: ['Too small.'] } } } }
      : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const hiddenOf = (name) => group(app, name).closest('[hidden]') !== null
  assert.equal(hiddenOf('name'), false)
  assert.equal(hiddenOf('cost'), true, 'cost is on the Pricing tab')
  await app.type(app.fieldInput('name'), 'Shelf 2')
  await app.submit()
  await sleep(100)
  assert.equal(hiddenOf('cost'), false, 'the 422 opened the Pricing tab')
  assert.equal(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('Pricing')).textContent, 'Pricing1')
  const reply = (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : path.startsWith('/audit') ? { body: { data: [], next_cursor: null, actors: NO_ACTORS } } : { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  const detail = await mount('/resources/articles/records/1', shelf(), reply)
  const terms = () => detail.$$('dt').map((dt) => dt.textContent)
  assert.ok(!terms().includes('cost'), 'not on Details')
  await detail.click(detail.$$('[role=tab]').find((tab) => tab.textContent === 'Pricing'))
  assert.ok(terms().includes('cost'), 'on the Pricing tab')
})

test('after Reload, visibility and repeater items follow the newer record', async () => {
  const older = { id: 1, name: 'Lamp', gift: true, gift_message: 'hi', variants: [{ sku: 'A' }, { sku: 'B' }], cost: 1, active: true }
  const newer = { ...older, gift: false, gift_message: null, variants: [{ sku: 'Z' }] }
  let reloaded = false
  const app = await mount('/resources/articles/records/1/edit', tabbed(), (method, path) =>
    method === 'PATCH'
      ? { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
      : path === '/resources/articles/records/1' && reloaded ? { body: { data: newer, version: 'v2', labels: {}, actions: RECORD_ACTIONS } } : path.startsWith('/resources/articles/records/1') ? { body: { data: older, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  assert.ok(shownFields(app).includes('gift_message'))
  await app.click(app.button('Add item'))
  await app.type(app.fieldInput('name'), 'Mine')
  reloaded = true
  await app.submit()
  await sleep(200)
  await app.click(app.button('Reload'))
  assert.ok(!shownFields(app).includes('gift_message'), 'hidden by the newer record')
  assert.deepEqual([...group(app, 'variants').querySelectorAll('[data-path=sku] input')].map((input) => input.value), ['Z'])
  assert.equal(app.fieldInput('name').value, 'Lamp')
})

test('a toggle stamps the browser clock on, sends null off, and restores the stored stamp', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('featured_since', { type: ['string', 'null'], format: 'date-time', title: 'Featured' }, { toggle: true }),
    field('verified_on', { type: ['string', 'null'], format: 'date', title: 'Verified' }, { toggle: true }),
  ]
  const created = await mount('/resources/articles/new', manifest({ fields }), createdAs({ data: { id: 7 } }))
  await created.type(created.fieldInput('title'), 'T')
  await created.click(group(created, 'featured_since').querySelector('[role=switch]'))
  await created.click(group(created, 'verified_on').querySelector('[role=switch]'))
  assert.match(group(created, 'featured_since').textContent, /since/)
  await created.submit()
  const body = created.writes()[0].body
  assert.ok(Math.abs(Date.parse(body.featured_since) - Date.now()) < 1000, body.featured_since)
  const today = new Date(Date.now() - new Date().getTimezoneOffset() * 60_000).toISOString().slice(0, 10)
  assert.equal(body.verified_on, today, 'a Date toggle stamps the local date')
  const stored = '2026-12-03T10:00:00Z'
  const record = { id: 1, title: 'T', featured_since: stored, verified_on: null }
  const reply = (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const edited = await mount('/resources/articles/records/1/edit', manifest({ fields }), reply)
  const toggle = (app) => group(app, 'featured_since').querySelector('[role=switch]')
  await edited.click(toggle(edited))
  assert.match(group(edited, 'featured_since').textContent, /Off/)
  await edited.click(toggle(edited))
  assert.match(group(edited, 'featured_since').textContent, /since/)
  await edited.type(edited.fieldInput('title'), 'T2')
  await edited.submit()
  assert.deepEqual(edited.writes()[0].body, { title: 'T2' }, 'on again restores the stored stamp (unchanged, not sent)')
  const off = await mount('/resources/articles/records/1/edit', manifest({ fields }), reply)
  await off.click(toggle(off))
  await off.submit()
  assert.deepEqual(off.writes()[0].body, { featured_since: null })
})

test('index cells summarize shaped values', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), ...Object.values(shapes).map((schema) => ({ ...schema, 'x-admin': { ...schema['x-admin'], show_in_list: true } })), field('featured_since', { type: ['string', 'null'], format: 'date-time' }, { toggle: true, show_in_list: true })]
  const row = { id: 1, labels: Array.from({ length: 10 }, (_, index) => `t${index}`), channels: ['web'], attributes: { a: '1', b: '2', c: '3', d: '4' }, seo: { title: 'Lamps' }, variants: [{ sku: 'A' }, { sku: 'B' }, { sku: 'C' }], featured_since: '2026-12-03T10:00:00Z' }
  const app = await mount('/resources/articles', manifest({ fields }), (method, path) => (isRows(path) ? { body: { data: [row], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path)))
  const text = app.$('table tbody').textContent
  assert.match(text, /\+2/, 'tags: one line of chips and +N')
  assert.match(text, /Web shop/)
  assert.match(text, /4 entries/)
  assert.match(text, /Lamps/, 'a nullable string property is the struct\'s cell')
  assert.match(text, /3 items/)
  assert.ok(app.$('table tbody [title="2026-12-03T10:00:00Z"] [aria-label=Yes]'), 'a toggle is a check mark with its date as the title')
  const blank = await mount('/resources/articles', manifest({ fields }), (method, path) => (isRows(path) ? { body: { data: [{ ...row, seo: { title: '' } }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path)))
  const cells = blank.$$('table tbody td').map((cell) => cell.textContent)
  assert.ok(cells.includes('—'), `an empty title is skipped: ${cells}`)
})

test('an unchanged file field is never sent; Remove sends null', async () => {
  const app = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path) => {
    if (method === 'PATCH') return { body: { data: { id: 1, title: 'B', image: null }, version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'B')
  await app.submit()
  await sleep(100)
  assert.deepEqual(app.writes()[0].body, { title: 'B' })

  const second = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path) => {
    if (method === 'PATCH') return { body: { data: { id: 1, title: 'A', image: null }, version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  })
  await second.click(second.button('Remove'))
  assert.match(second.$('[data-file-input]').textContent, /removed/)
  await second.click(second.button('Reset'))
  assert.match(second.$('[data-file-input]').textContent, /mug\.png/, 'Reset returns to the stored file')
  await second.click(second.button('Remove'))
  await second.submit()
  await sleep(100)
  assert.deepEqual(second.writes()[0].body, { image: null })
})

test('a file larger than max_size is refused in the browser, without a request', async () => {
  const app = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path) =>
    path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'A', image: null }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  await m17Choose(app, 'big.png', 5000)
  assert.equal(app.calls.filter((call) => call.path === '/uploads').length, 0)
  assert.match(app.$('[data-file-input]').textContent, /larger than/)
})

test('an index cell shows a 32 px lazy thumbnail; a public file uses its url [trim-1]', async () => {
  const app = await mount('/resources/articles', m17FileSchema(), (method, path) =>
    isRows(path) ? { body: { data: [{ id: 1, title: 'A', image: m17Image }, { id: 2, title: 'B', image: { ...m17Image, url: 'https://cdn.example/b.png' } }], page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path))
  const images = app.$$('tbody img[data-file-thumb]')
  assert.equal(images.length, 2)
  assert.equal(images[0].getAttribute('width'), '32')
  assert.equal(images[0].getAttribute('loading'), 'lazy')
  assert.equal(images[0].getAttribute('alt'), 'mug.png')
  assert.equal(images[0].getAttribute('src'), '/admin/api/v2/resources/articles/records/1/files/image?v=abc123')
  assert.equal(images[1].getAttribute('src'), 'https://cdn.example/b.png')
})

test('the first breadcrumb keeps its width, so a crumb added on the right moves no crumb', async () => {
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] }), () => ({ body: { data: { id: 1, title: 'T' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }))
  const crumbs = app.$$('header nav[aria-label=Breadcrumb] > span')
  assert.equal(crumbs.length, 3)
  assert.ok(crumbs[0].classList.contains('shrink-0'), 'the section crumb never shrinks')
  assert.ok(!crumbs[1].classList.contains('shrink-0') && !crumbs[2].classList.contains('shrink-0'), 'the record and page crumbs truncate')
})
const ruRows = (method, path) => {
  if (path === '/admin/lang/ru.test.json') return { body: ruCatalog() }
  if (isCount(path)) return countOf(3)
  if (shellRead(method, path)) return incidental(method, path)
  return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
}

test('a registered language translates backroom text, app labels and count forms', async () => {
  const app = await mount('/resources/articles', m10Manifest(), ruRows, { bootstrap: ruBootstrap })
  const main = app.$('main').textContent
  assert.equal(app.dom.window.document.documentElement.lang, 'ru')
  assert.match(main, /Статьи/)
  assert.match(main, /Создать: статья/)
  assert.match(main, /Заголовок/)
  assert.ok(app.$('main input[placeholder]')?.getAttribute('placeholder').startsWith('Поиск: статьи'))
  for (const english of ['New article', 'Search articles', 'Articles']) assert.ok(!main.includes(english), `"${english}" is still shown`)
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  assert.match(app.$('main').textContent, /Выбрано: 2/)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Опубликовать'))
  const dialog = app.$('[role=dialog]').textContent
  assert.match(dialog, /Применяется к 2 статьи/)
  assert.match(dialog, /Изменит 2 статьи\./)
  assert.match(dialog, /Опубликовать эти статьи\?/)
  // A string the catalog lacks falls back to English, never to its key.
  assert.ok(!/\b(list|action|form|shell)\.[a-z_]+/.test(dialog), dialog)
})

test('the language menu posts the choice and reloads, the browser language clears it, and a refusal stays put', async () => {
  let refuse = false
  const app = await mount('/', manifest({ fields: [] }), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: ruCatalog() }
    if (path === '/locale') return refuse ? { status: 422, body: { error: { code: 'validation_failed', message: 'No.' } } } : { status: 204, body: '' }
    return incidental(method, path)
  }, { bootstrap: ruBootstrap })
  const reloads = () => app.dom.window.__backroomReloads ?? 0
  const menu = async () => app.click(app.$$('aside button').find((button) => button.textContent.includes('user:1')))
  await menu()
  const items = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  assert.ok(items.includes('English') && items.includes('Русский'), items.join('|'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'English'))
  assert.equal(reloads(), 1, 'a stored choice reloads the page')
  await menu()
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'Browser language'))
  assert.deepEqual(app.calls.filter((call) => call.path === '/locale').map((call) => [call.method, call.body]), [['POST', { locale: 'en' }], ['POST', { locale: null }]])
  assert.equal(reloads(), 2)
  refuse = true
  await menu()
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'English'))
  assert.equal(reloads(), 2, 'a refused choice leaves the page as it is')
})

test('plural forms follow the catalog language, a missing category falls back to other', async () => {
  const core = await i18nCore({
    locale: 'ru',
    name: 'Русский',
    strings: {
      'audit.events': { one: '{count} событие', few: '{count} события', many: '{count} событий', other: '{count} события' },
      'run.targets': { one: '{count} цель', other: '{count} целей' },
      'list.rows': { '=0': 'нет строк', '=21': 'очко', one: '{count} строка', other: '{count} строк' },
    },
  })
  const fraction = new Intl.NumberFormat('ru').format(1.5)
  assert.deepEqual([0, 1, 2, 5, 21, 1.5].map((count) => core.t('audit.events', { count })), ['0 событий', '1 событие', '2 события', '5 событий', '21 событие', `${fraction} события`])
  assert.equal(core.t('run.targets', { count: 3 }), '3 целей', 'few is missing: other')
  assert.equal(core.t('run.targets', { count: 21 }), '21 цель')
  // As in Laravel's language files, a form for the very number wins over its category's.
  assert.deepEqual([0, 1, 21, 2].map((count) => core.t('list.rows', { count })), ['нет строк', '1 строка', 'очко', '2 строк'])
})

test('appText picks count forms, and lowercasing follows the template catalog', async () => {
  const core = await i18nCore({
    locale: 'ru',
    name: 'Русский',
    lowercase_labels: false,
    strings: { 'list.new_record': 'Создать: {label}' },
    app: { Article: 'Статья', Articles: { label: 'Статьи', count: { one: 'статья', few: 'статьи', many: 'статей', other: 'статьи' } }, Title: 'Заголовок' },
  })
  assert.equal(core.appText('Title'), 'Заголовок')
  assert.equal(core.appText('Unknown text'), 'Unknown text')
  assert.equal(core.appText('Articles'), 'Статьи')
  const labels = { label: 'Article', plural: 'Articles' }
  assert.deepEqual([1, 2, 5, 21].map((count) => core.appText(labels, { count })), ['статья', 'статьи', 'статей', 'статья'])
  // The Russian template doesn't lowercase (`lowercase_labels: false`); an English fallback template does.
  assert.equal(core.t('list.new_record', { label: { app: 'Article', lower: true } }), 'Создать: Статья')
  assert.equal(core.t('list.none_match', { label: { app: 'Articles', lower: true } }), 'No статьи match')
  // Without count forms: the translated label, singular for 1.
  const plain = await i18nCore({ locale: 'ru', name: 'Русский', app: { Tag: 'Метка', Tags: 'Метки' } })
  assert.equal(plain.appText({ label: 'Tag', plural: 'Tags' }, { count: 1 }), 'Метка')
  assert.equal(plain.appText({ label: 'Tag', plural: 'Tags' }, { count: 4 }), 'Метки')
})

test("Back never steps into another panel's entries in the same tab", async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), () => recordReply(), {
    bootstrap: { panel: 'support' },
    before: (window) => window.history.replaceState({ backroomIndex: 5, backroomPanel: 'main' }, ''),
  })
  // A traversal onto main's entry (as Back from a later support page would land on) is index 0 here.
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate', { state: { backroomIndex: 4, backroomPanel: 'main' } }))
  await sleep(50)
  let backs = 0
  app.dom.window.history.back = () => { backs += 1 }
  await app.click(app.button('Cancel'))
  await sleep(200)
  assert.equal(backs, 0, "Cancel doesn't go Back into main's entries")
  assert.match(app.dom.window.location.pathname, /\/resources\/articles\/records\/1$/)
})

test('a collapsible panel the person closed opens for an error, and actor-key defaults say Automatic', async () => {
  const schema = m28aLayout()
  schema.resources[0].fields.push(field('assignee', { type: ['integer', 'null'] }, { panel: 'Main', kind: 'integer', server_value: 'default_actor_key' }))
  const app = await mount('/resources/articles/new', schema, (method, path) =>
    method === 'POST' ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Too short.'] } } } } : incidental(method, path))
  assert.equal(app.fieldInput('assignee').getAttribute('placeholder'), 'Automatic')
  const panel = group(app, 'title').closest('details')
  panel.open = false
  await app.submit()
  await sleep(100)
  assert.equal(panel.open, true, 'the error is shown, not hidden in a closed panel')
})

test('"Automatic" only on create, and on a nullable relation picker, which then leaves the field out', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { kind: 'string' }),
    field('assignee', { type: ['integer', 'null'] }, { kind: 'integer', server_value: 'default_actor_key' }),
    field('owner_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', server_value: 'default_actor_key', relation: { target_resource: 'articles', display_field: 'title' } }),
  ] })
  const created = await mount('/resources/articles/new', schema, (method, path) => (method === 'POST' ? { status: 201, body: { data: { id: 1 }, version: 'v1', links: {} } } : incidental(method, path)))
  const picker = (app) => group(app, 'owner_id').querySelector('select')
  const empty = picker(created).querySelector('option[value=""]')
  assert.equal(empty.textContent, 'Automatic', 'the picker says the server fills it in')
  await created.type(created.fieldInput('title'), 'Hello')
  await created.submit()
  await sleep(50)
  const sent = JSON.parse(created.raws.at(-1))
  assert.equal('owner_id' in sent, false, 'left out, so the server records the actor')
  assert.equal('assignee' in sent, false)

  const edited = await mount('/resources/articles/records/1/edit', schema, (method, path) => (path === '/resources/articles/records/1' ? recordReply({ id: 1, title: 'Hello', assignee: null, owner_id: null }) : incidental(method, path)))
  assert.notEqual(edited.fieldInput('assignee').getAttribute('placeholder'), 'Automatic', 'a create-time default says nothing on edit')
  assert.notEqual(picker(edited).querySelector('option[value=""]').textContent, 'Automatic')
})

const m28aLayout = (extra = {}) => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { panel: 'Main' }),
    field('code', { type: 'string' }, { panel: 'Main', writable_on_create: true, writable_on_update: false }),
    field('avatar', { type: 'string' }, { panel: 'Side', writable: false, writable_on_create: false, writable_on_update: false, display: { type: 'image_url' } }),
    field('status', { type: 'string', default: 'draft' }, { panel: 'Side', writable: false, writable_on_create: false, writable_on_update: false, display: { type: 'badge', tones: [['draft', 'warning']] } }),
    field('flags', { type: ['object', 'null'], additionalProperties: { type: 'boolean' } }, { panel: 'Main', kind: 'key_value' }),
  ] })
  schema.resources[0].layout = {
    tabs: [],
    panels: [
      { name: 'Main', tab: null, columns: 2, aside: false, collapsed: false, collapsible: true, description: null },
      { name: 'Side', tab: null, columns: 1, aside: true, collapsed: false, description: null },
    ],
    wide: true,
    ...extra,
  }
  return schema
}

test('collapsible panels, values in an aside, read-only-on-update fields and boolean maps', async () => {
  const record = { id: 1, title: 'Lamp', code: 'L-1', avatar: 'https://images.example.com/l.png', status: 'draft', flags: { beta: false } }
  const edit = await mount('/resources/articles/records/1/edit', m28aLayout(), (method, path) =>
    method === 'PATCH' ? { body: { data: record, version: 'v2', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const main = group(edit, 'title').closest('details')
  assert.equal(main.open, true, 'a collapsible panel starts open')
  assert.equal(main.dataset.collapsible, 'true')
  // The aside shows its values, with their displays, and no inputs.
  const avatar = group(edit, 'avatar')
  assert.ok(avatar.hasAttribute('data-aside-value'))
  assert.ok(avatar.querySelector('input') === null)
  assert.equal(avatar.querySelector('img[data-image-url]').getAttribute('src'), 'https://images.example.com/l.png')
  assert.match(group(edit, 'status').querySelector('span span').className, /text-warning|bg-warning/)
  // Writable on create only: a disabled input on edit (not in an aside).
  assert.equal(group(edit, 'code').querySelector('input').disabled, true)
  // A map of booleans is a switch per row.
  const flag = group(edit, 'flags').querySelector('[data-path=beta] input[type=checkbox]')
  assert.ok(flag, 'a switch')
  assert.equal(flag.checked, false)
  flag.click()
  await sleep(50)
  await edit.submit()
  await sleep(100)
  assert.deepEqual(edit.writes().map((write) => write.body), [{ flags: { beta: true } }], 'a boolean, and nothing from the aside')

  // Create: the aside shows a default as a value and leaves the rest out.
  const create = await mount('/resources/articles/new', m28aLayout(), createdAs({ data: { id: 2 } }))
  assert.equal(group(create, 'avatar'), undefined, 'no default, so left out')
  const status = group(create, 'status')
  assert.ok(status.hasAttribute('data-aside-value'))
  assert.match(status.textContent, /draft/)
  assert.equal(create.fieldInput('code').disabled, false, 'writable on create')

  // The record page: the collapsible panel starts open there too.
  const page = await mount('/resources/articles/records/1', m28aLayout(), () => recordReply(record))
  const details = page.$('details[data-collapsible]')
  assert.ok(details)
  assert.equal(details.open, true)
  assert.match(page.$$('main dd').map((cell) => cell.textContent).join(' '), /beta\s*No/, 'a boolean map entry reads Yes or No')
})

// ── Relation filters, conditional writes, pickers and action inputs ─────────────────────────────

/** Each `<label>` wraps one control at most and no other label; every `aria-labelledby` names a unique id. */
function labelsAreSound(root, document) {
  for (const label of root.querySelectorAll('label')) {
    assert.equal(label.querySelectorAll('label').length, 0, 'no label inside a label')
    assert.ok(label.querySelectorAll('input, select, textarea, button').length <= 1, `one control per label: ${label.textContent}`)
  }
  const ids = [...document.querySelectorAll('[id]')].map((element) => element.id)
  assert.equal(new Set(ids).size, ids.length, 'unique ids')
}
const nameOf = (document, element) => (element.getAttribute('aria-labelledby') ?? '').split(' ').map((id) => document.getElementById(id)?.textContent ?? '').join(' ').trim()

test('choices, pickers and provider selects are groups named by their field; stacked forms keep ids unique', async () => {
  const variant = (value, title, description) => ({ const: value, title, description })
  const schema = withAction(m10Manifest(), actionEntry({
    name: 'export', label: 'Export', side_effect: 'read_only', target: 'standalone', placement: ['index'],
    input_schema: {
      type: 'object',
      properties: {
        mode: { type: 'string', title: 'Mode', enum: ['summary', 'full'], oneOf: [variant('summary', 'Summary', 'Totals only.'), variant('full', 'Full', 'Every row.')] },
        parts: { type: 'array', title: 'Parts', items: { type: 'string', enum: ['head', 'body'], oneOf: [variant('head', 'Header', 'The first row.'), variant('body', 'Body', 'The rest.')] } },
      },
    },
  }))
  const app = await mount('/resources/articles', schema, () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('main button[aria-label="More"]'))
  app.$$('[role=menuitem]').find((item) => item.textContent === 'Export').click()
  await sleep(30)
  const document = app.dom.window.document
  const dialog = app.$('[role=dialog]')
  labelsAreSound(dialog, document)
  assert.equal(nameOf(document, dialog.querySelector('[role=radiogroup]')), 'Mode')
  assert.equal(nameOf(document, dialog.querySelector('input[type=checkbox]').closest('[aria-labelledby]')), 'Parts')

  const inline = m28bInline()
  inline.resources[0].fields.push(field('warehouse', { type: ['string', 'null'] }, { options: 'dynamic' }))
  inline.resources.find((resource) => resource.slug === 'cities').fields.push(field('title', { type: 'string' }))
  const form = await mount('/resources/articles/new', inline, (method, path) => {
    if (path.startsWith('/resources/articles/options?field=warehouse')) return { body: { data: [{ value: 'north', label: 'North hub' }] } }
    return incidental(method, path)
  })
  await sleep(50)
  const page = form.dom.window.document
  labelsAreSound(page.querySelector('form'), page)
  assert.equal(nameOf(page, group(form, 'city_id').querySelector('select')), 'city_id')
  assert.equal(group(form, 'city_id').querySelector('input').getAttribute('aria-label'), 'Search…', 'the search box has its own name')
  assert.equal(nameOf(page, group(form, 'warehouse').querySelector('select')), 'warehouse')
  assert.equal(nameOf(page, group(form, 'tags').querySelector('select')), 'tags')
  await form.click(group(form, 'city_id').querySelector('[data-inline-create]'))
  labelsAreSound(page, page)
})

test('described enum inputs show radios with descriptions, a select with the chosen description, and titled checkboxes', async () => {
  const variant = (value, title, description) => ({ const: value, title, description })
  const many = ['a', 'b', 'c', 'd', 'e', 'f', 'g']
  const schema = withAction(m10Manifest(), actionEntry({
    name: 'export', label: 'Export', side_effect: 'read_only', target: 'standalone', placement: ['index'],
    input_schema: {
      type: 'object',
      properties: {
        mode: { type: 'string', title: 'Mode', enum: ['summary', 'full'], oneOf: [variant('summary', 'Summary', 'Totals only.'), variant('full', 'Full', 'Every row.')] },
        format: { type: 'string', title: 'Format', enum: many, oneOf: many.map((value) => variant(value, `Format ${value}`, `About ${value}.`)) },
        parts: { type: 'array', title: 'Parts', items: { type: 'string', enum: ['head', 'body'], oneOf: [variant('head', 'Header', 'The first row.'), variant('body', 'Body', 'The rest.')] } },
      },
      required: ['mode'],
    },
  }))
  const app = await mount('/resources/articles', schema, (method) => (method === 'POST' ? { body: completed({ message: 'Done.' }) } : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('main button[aria-label="More"]'))
  app.$$('[role=menuitem]').find((item) => item.textContent === 'Export').click()
  await sleep(30)
  const dialog = app.$('[role=dialog]')
  const radios = dialog.querySelector('[role=radiogroup][data-described-options]')
  assert.ok(radios, 'two described variants are radio buttons')
  assert.match(radios.textContent, /Summary.*Totals only\..*Full.*Every row\./s)
  const full = [...radios.querySelectorAll('label')].find((label) => label.textContent.startsWith('Full')).querySelector('input')
  await app.click(full)
  assert.equal(full.checked, true)

  const format = app.fieldInput('Format')
  assert.equal(format.tagName, 'SELECT', 'seven variants stay a select')
  format.value = '2'
  format.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(10)
  assert.equal(dialog.querySelector('[data-option-description]')?.textContent, 'About c.', 'the chosen variant is described')
  assert.match(dialog.textContent, /Header.*The first row\..*Body.*The rest\./s, 'checkboxes show titles and descriptions')
  assert.doesNotMatch(dialog.textContent, /\bhead\b/, 'not the raw values')
})

test('a conditional input shows with its controller and is never sent hidden; default_all starts with every choice', async () => {
  const schema = withAction(m10Manifest(), actionEntry({
    name: 'export', label: 'Export', side_effect: 'read_only', target: 'standalone', placement: ['index'],
    input_schema: {
      type: 'object',
      properties: {
        mode: { type: 'string', title: 'Mode', enum: ['summary', 'full'], oneOf: [{ const: 'summary', description: 'Totals only.' }, { const: 'full', description: 'Every row.' }] },
        detail: { type: ['string', 'null'], title: 'Detail', description: 'Columns to add. Only used when Mode is full.', 'x-admin': { visible_when: { op: 'eq', col: 'mode', val: 'full' } } },
        regions: { type: 'array', title: 'Regions', items: { type: 'string' }, default: [], 'x-admin': { options: 'computed', default_all: true } },
      },
      required: ['mode'],
    },
  }))
  const open = async () => {
    const app = await mount('/resources/articles', schema, (method, path) => {
      if (shellRead(method, path)) return incidental(method, path)
      if (path === '/resources/articles/actions/export/options/regions') return { body: { data: [{ value: 'eu', label: 'Europe' }, { value: 'us', label: 'Americas' }] } }
      if (method === 'POST') return { body: completed({ message: 'Done.' }) }
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    await app.click(app.$('main button[aria-label="More"]'))
    app.$$('[role=menuitem]').find((item) => item.textContent === 'Export').click()
    await sleep(60)
    return app
  }
  const choose = async (app, title) => {
    const radio = [...app.$('[role=dialog] [role=radiogroup]').querySelectorAll('label')].find((label) => label.textContent.startsWith(title)).querySelector('input')
    await app.click(radio)
    await sleep(10)
  }

  const app = await open()
  assert.ok(!app.fieldInput('Detail'), 'hidden while Mode is unset')
  const regions = app.fieldInput('Regions')
  assert.deepEqual([...regions.selectedOptions].map((option) => option.value), ['eu', 'us'], 'every offered region starts picked')
  await choose(app, 'Full')
  assert.ok(app.fieldInput('Detail'), 'shown once Mode is full')
  await app.type(app.fieldInput('Detail'), 'totals')
  await choose(app, 'Summary')
  assert.ok(!app.fieldInput('Detail'), 'hidden again')
  await app.submit()
  assert.deepEqual(app.writes().at(-1).body, { target_ids: [], input: { mode: 'summary', regions: ['eu', 'us'] } }, 'the hidden input is not sent, even with a value typed')

  // Shown, it is sent; an explicit empty list stays empty.
  const again = await open()
  await choose(again, 'Full')
  await again.type(again.fieldInput('Detail'), 'totals')
  const list = again.fieldInput('Regions')
  for (const option of list.options) option.selected = false
  list.dispatchEvent(new again.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
  await again.submit()
  assert.deepEqual(again.writes().at(-1).body, { target_ids: [], input: { mode: 'full', detail: 'totals', regions: [] } })
})

test('a list filter keeps the comma being typed; a provider list scrolls, and its select keeps an unoffered active value', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  schema.resources[0].filters = [
    { name: 'ships_from', label: 'Ships from any of', help: null, input_schema: { type: 'array', items: { type: 'string' } } },
    { name: 'in_hubs', label: 'Hubs', help: null, input_schema: { type: 'array', items: { type: 'string' } }, options: 'dynamic' },
    { name: 'in_warehouse', label: 'Warehouse', help: null, input_schema: { type: 'string' }, options: 'dynamic' },
  ]
  const offered = { body: { data: [{ value: 'north', label: 'North hub' }, { value: 'south', label: 'South hub' }] } }
  const app = await mount('/resources/articles?filter[in_warehouse]=east', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('/filters/in_hubs/options') || path.includes('/filters/in_warehouse/options')) return offered
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await addFilter(app, 'Ships from any of')
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  await app.type(input, 'NL,')
  assert.equal(input.value, 'NL,', 'the comma stays')
  await app.type(input, 'NL, BE')
  await press(app, 'Enter', input)
  assert.equal(lists(app).at(-1), '/resources/articles?filter%5Bin_warehouse%5D=east&filter%5Bships_from%5D=NL%2CBE')

  await addFilter(app, 'Hubs')
  await sleep(50)
  const box = filterPanel(app).querySelector('input[type=checkbox]').closest('[role=group]')
  assert.match(box.className, /card-scroll/, 'a long provider list scrolls in the panel')
  await press(app, 'Escape')

  await app.click(app.$('[data-chip=in_warehouse] [data-trigger]'))
  await sleep(50)
  const east = panelButton(app, 'east')
  assert.equal(east?.getAttribute('aria-pressed'), 'true', 'the active value stays chosen though no longer offered')
})

const shipmentFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }),
  field('status', { type: 'string', enum: ['pending', 'shipped', 'delivered'], default: 'pending' }),
  field('shipping_note', { type: ['string', 'null'] }, { readonly_when: { op: 'in', col: 'status', vals: ['shipped', 'delivered'] } }),
  field('tracking', { type: ['string', 'null'] }, { required_when: { op: 'eq', col: 'status', val: 'shipped' } }),
]

test('on create a read-only-when field follows the draft and a required-when field is marked and checked', async () => {
  const app = await mount('/resources/articles/new', manifest({ fields: shipmentFields() }), createdAs({ data: { id: 7 } }))
  await app.type(app.fieldInput('title'), 'T')
  await app.type(app.fieldInput('shipping_note'), 'sealed')
  assert.ok(!app.fieldInput('shipping_note').disabled, 'pending: the note is editable')
  assert.doesNotMatch(group(app, 'tracking').textContent, /\*/, 'pending: tracking is optional')
  await choose(app, app.fieldInput('status'), '1')
  assert.ok(app.fieldInput('shipping_note').disabled, 'shipped: the note is read-only')
  assert.match(group(app, 'tracking').textContent, /\*/, 'shipped: tracking is required')
  await app.submit()
  assert.equal(app.writes().length, 0)
  assert.match(group(app, 'tracking').textContent, /This field is required\./)
  await app.type(app.fieldInput('tracking'), 'T-1')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { title: 'T', status: 'shipped', tracking: 'T-1' }, 'the read-only note is left out, so its default applies')
})

test('on edit the stored values decide read-only, and the draft decides required', async () => {
  const record = { id: 1, title: 'T', status: 'shipped', shipping_note: 'packed', tracking: null }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: shipmentFields() }), (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  assert.ok(app.fieldInput('shipping_note').disabled, 'stored shipped: read-only')
  await choose(app, app.fieldInput('status'), '0')
  assert.ok(app.fieldInput('shipping_note').disabled, 'flipping the status in the draft keeps it read-only')
  assert.doesNotMatch(group(app, 'tracking').textContent, /\*/, 'the draft is pending: tracking is optional')
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { status: 'pending' })
})

test('on edit a legacy empty required-when field blocks only an edit that triggers it', async () => {
  const record = { id: 1, title: 'T', status: 'shipped', shipping_note: null, tracking: null }
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: shipmentFields() }), (method, path) => (method === 'PATCH' ? { body: { data: record, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  await app.type(app.fieldInput('title'), 'T2')
  await app.submit()
  assert.deepEqual(app.writes()[0]?.body, { title: 'T2' }, 'an unrelated edit of a legacy row saves')
  const pending = { ...record, status: 'pending' }
  const other = await mount('/resources/articles/records/1/edit', manifest({ fields: shipmentFields() }), (method, path) => (method === 'PATCH' ? { body: { data: pending, version: 'v1', links: {} } } : path.startsWith('/resources/articles/records/1') ? { body: { data: pending, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  await choose(other, other.fieldInput('status'), '1')
  await other.submit()
  assert.equal(other.writes().length, 0, 'changing the controller triggers the rule')
  assert.match(group(other, 'tracking').textContent, /This field is required\./)
})

test('an integer choices controller decides its conditions by value', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('priority', { type: 'integer', enum: [0, 1, 2], oneOf: [{ const: 0, title: 'Low' }, { const: 1, title: 'Normal' }, { const: 2, title: 'Urgent' }] }, { int_range: { min: -2147483648, max: 2147483647 } }),
    field('reason', { type: ['string', 'null'] }, { readonly_when: { op: 'eq', col: 'priority', val: 2 } }),
  ]
  const at = (priority) => ({ id: 1, title: 'T', priority, reason: null })
  const low = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => (path.startsWith('/resources/articles/records/1') ? { body: { data: at(0), version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  assert.ok(!low.fieldInput('reason').disabled, 'low: the reason is editable')
  const urgent = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => (path.startsWith('/resources/articles/records/1') ? { body: { data: at(2), version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  assert.ok(urgent.fieldInput('reason').disabled, 'urgent: the reason is read-only')
})

const deliveryFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('ref', { type: 'string' }),
  field('country_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'countries', display_field: 'name' } }),
  field('city_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'cities', display_field: 'name' }, picker: { purpose: 'write', with: ['country_id'] } }),
]

test('a write picker sends the record and the draft controller, refetches when it changes, and asks nothing without one', async () => {
  const record = { id: 4, ref: 'R', country_id: 1, city_id: 1 }
  const cities = { 1: [{ value: 1, label: 'Amsterdam' }], 2: [{ value: 3, label: 'Berlin' }] }
  const app = await mount('/resources/articles/records/4/edit', manifest({ fields: deliveryFields() }), (method, path) => {
    if (path.startsWith('/resources/articles/options?field=city_id')) return { body: { data: cities[new URLSearchParams(path.split('?')[1]).get('with[country_id]')] ?? [] } }
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 1, label: 'NL' }, { value: 2, label: 'DE' }] } }
    return path.startsWith('/resources/articles/records/4') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)
  })
  await sleep(300)
  const reads = () => app.calls.filter((call) => call.path.startsWith('/resources/articles/options?field=city_id')).map((call) => new URLSearchParams(call.path.split('?')[1]))
  assert.equal(reads().length, 1)
  assert.deepEqual([reads()[0].get('purpose'), reads()[0].get('id'), reads()[0].get('with[country_id]')], ['set', '4', '1'])
  await choose(app, group(app, 'country_id').querySelector('select'), '2')
  await sleep(300)
  assert.equal(reads().at(-1).get('with[country_id]'), '2', 'the draft controller')
  assert.match(group(app, 'city_id').textContent, /Berlin/)
  await choose(app, group(app, 'country_id').querySelector('select'), '')
  const before = reads().length
  await sleep(300)
  assert.equal(reads().length, before, 'no controller, no request')
})

test('a write refetches the provider options on screen', async () => {
  const schema = m28bInline()
  schema.resources[0].fields.push(field('warehouse', { type: ['string', 'null'] }, { options: 'dynamic' }))
  let hubs = [{ value: 'north', label: 'North hub' }]
  const app = await mount('/resources/articles/new', schema, (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') {
      hubs = [...hubs, { value: 'east', label: 'East hub' }]
      return { status: 201, body: { data: { id: 9, name: body.name }, version: 'v1', links: {} } }
    }
    if (path.startsWith('/resources/articles/options?field=warehouse')) return { body: { data: hubs } }
    return incidental(method, path)
  })
  await sleep(50)
  const select = () => group(app, 'warehouse').querySelector('select')
  assert.deepEqual([...select().options].slice(1).map((option) => option.value), ['north'])
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(250)
  assert.deepEqual([...select().options].slice(1).map((option) => option.value), ['north', 'east'], 'a provider may read what the write changed')
})

test('a city created while the panel changed closes its dialog and says so', async () => {
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) =>
    method === 'POST' && path === '/resources/cities' ? { delay: 200, status: 201, body: written({ id: 9, name: body.name }) } : incidental(method, path))
  await sleep(50)
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => app.writes().length === 1)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => toastTexts(app).some((text) => /City created/.test(text)))
  assert.ok(app.$('[role=dialog]') === null)
})

test('a city refused while the panel changed keeps its dialog and says why', async () => {
  const app = await mount('/resources/articles/new', m28bInline(), (method, path) =>
    method === 'POST' && path === '/resources/cities' ? { delay: 200, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } } : incidental(method, path))
  await sleep(50)
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => app.writes().length === 1)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => /Not now\./.test(app.$('[role=dialog]')?.textContent ?? ''))
  assert.equal(dialogForm(app).querySelector('input').value, 'Utrecht')
})

test('a city whose key is being checked when the panel changes closes its dialog and says so', async () => {
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') return { status: 201, body: written({ id: 9, name: body.name }) }
    if (path.startsWith('/resources/articles/options?field=city_id') && params(path).get('key') === '9') return { delay: 300, body: { data: [{ value: 9, label: 'Utrecht' }] } }
    if (path.startsWith('/resources/articles/options?field=country_id')) return { body: { data: [{ value: 1, label: 'NL' }] } }
    return incidental(method, path)
  })
  await waitFor(() => group(app, 'country_id').querySelector('option[value="1"]'))
  await choose(app, group(app, 'country_id').querySelector('select'), '1')
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => app.calls.some((call) => call.path.startsWith('/resources/articles/options?field=city_id') && params(call.path).get('key') === '9'))
  cacheApi(app).setRevision('"other"')
  await waitFor(() => app.$('[role=dialog]') === null)
  assert.ok(toastTexts(app).some((text) => /City created/.test(text)))
})

test('a city refused after its edit form started over says why', async () => {
  const app = await mount('/resources/articles/records/1/edit', m28bInline(), (method, path) => {
    if (method === 'POST') return { delay: 200, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }
    if (path === '/resources/articles/records/1') return { body: record({ id: 1, title: 'a', country_id: null, city_id: null, tags: [] }) }
    return incidental(method, path)
  })
  await waitFor(() => group(app, 'city_id'))
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => app.writes().length === 1)
  cacheApi(app).setRevision('"other"')
  await waitFor(() => toastTexts(app).some((text) => /Not now\./.test(text)))
})

test('a city created from an edit form that started over says so', async () => {
  const app = await mount('/resources/articles/records/1/edit', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') return { delay: 200, status: 201, body: written({ id: 9, name: body.name }) }
    if (path === '/resources/articles/records/1') return { body: record({ id: 1, title: 'a', country_id: null, city_id: null, tags: [] }) }
    return incidental(method, path)
  })
  await waitFor(() => group(app, 'city_id'))
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => app.writes().length === 1)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => app.$('[role=dialog]') === null)
  await waitFor(() => toastTexts(app).some((text) => /City created/.test(text)))
})

test('"New city" creates in a dialog, probes the new key with the field\'s write scope and chooses it; the parent draft stays', async () => {
  const created = []
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') {
      created.push(body)
      return { status: 201, body: written({ id: 9, name: body.name }) }
    }
    if (method === 'POST') return { status: 201, body: { data: { id: 1 }, version: 'v1', links: {} } }
    if (path.startsWith('/resources/articles/options?field=country_id')) return { body: { data: [{ value: 1, label: 'NL' }] } }
    if (path.startsWith('/resources/articles/options?field=city_id') && params(path).get('key') === '9') return { body: { data: [{ value: 9, label: 'Utrecht' }] } }
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Draft title')
  await sleep(250)
  await choose(app, group(app, 'country_id').querySelector('select'), '1')
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  assert.match(app.$('[role=dialog]').textContent, /New city/)
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(250)
  assert.deepEqual(created, [{ name: 'Utrecht' }])
  assert.equal(app.writes().filter((call) => call.path === '/resources/articles').length, 0, 'the dialog\'s submit never reaches the parent form')
  const probe = app.calls.filter((call) => call.path.startsWith('/resources/articles/options?field=city_id') && params(call.path).get('key')).map((call) => params(call.path))
  assert.equal(probe.length, 1)
  assert.deepEqual([probe[0].get('purpose'), probe[0].get('key'), probe[0].get('with[country_id]'), probe[0].get('id')], ['create', '9', '1', null])
  assert.ok(app.$('[role=dialog]') === null, 'the dialog closed')
  assert.equal(group(app, 'city_id').querySelector('select').value, '9', 'the eligible record is chosen')
  assert.match(group(app, 'city_id').textContent, /Utrecht/)
  assert.equal(app.fieldInput('title').value, 'Draft title', 'the parent draft is kept')
  await app.type(group(app, 'city_id').querySelector('input'), 'no such city')
  await sleep(400)
  assert.equal(group(app, 'city_id').querySelector('select').selectedOptions[0].textContent, 'Utrecht', 'a search that misses it keeps its name')
  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/articles/options?field=city_id') && params(call.path).get('key')).length, 1, 'and asks for it no second time')
  await app.submit()
  const write = app.writes().find((call) => call.path === '/resources/articles')
  assert.equal(write.body.city_id, 9)
  assert.equal(write.body.title, 'Draft title')
})

test('a many field adds the created record as a chip, probed with its own purpose; no button without create_inline', async () => {
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/tags') return { status: 201, body: written({ id: 5, name: body.name }) }
    if (path.startsWith('/resources/articles/options?field=tags') && params(path).get('key') === '5') return { body: { data: [{ value: 5, label: 'urgent' }] } }
    if (method === 'POST' && path === '/resources/articles') return { status: 201, body: written({ id: 7 }) }
    return incidental(method, path)
  })
  await app.click(group(app, 'tags').querySelector('[data-inline-create]'))
  assert.match(app.$('[role=dialog]').textContent, /New tag/)
  await app.type(dialogForm(app).querySelector('input'), 'urgent')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(250)
  const probe = app.calls.find((call) => call.path.startsWith('/resources/articles/options?field=tags') && params(call.path).get('key'))
  assert.equal(params(probe.path).get('purpose'), 'create')
  assert.match(group(app, 'tags').textContent, /urgent/, 'the chip')
  await app.submit()
  assert.deepEqual(app.writes().find((call) => call.path === '/resources/articles').body.tags, { add: [5] })

  const plain = await mount('/resources/articles/new', m28bInline({ inline: false }), incidental)
  assert.ok(plain.$('[data-inline-create]') === null)
})

test('the banner renders its tone, markdown and link, and is never read without has_banner', async () => {
  const app = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner: m30Banner() }, headers: { ETag: '"b1"' } } : incidental(method, path)))
  const banner = app.$('[data-banner]')
  assert.ok(banner, 'a banner')
  assert.equal(banner.dataset.banner, 'maint-1')
  assert.equal(banner.getAttribute('role'), 'status')
  assert.ok(banner.className.includes('bg-warning-soft'), banner.className)
  assert.equal(banner.querySelector('[data-markdown] strong')?.textContent, 'tonight')
  const anchor = banner.querySelector('a')
  assert.equal(anchor.getAttribute('href'), 'https://status.example.com')
  assert.equal(anchor.getAttribute('target'), '_blank')
  assert.equal(anchor.getAttribute('rel'), 'noopener noreferrer')
  assert.ok(banner.querySelector('button[aria-label=Dismiss]'), 'dismissible')
  assert.ok(banner.closest('main'), 'above the page, inside main')

  const local = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner: m30Banner({ link: { label: 'Runbook', href: '/runbook' }, dismissible: false }) } } : incidental(method, path)))
  const pinned = local.$('[data-banner]')
  assert.ok(pinned.querySelector('a').getAttribute('target') === null, 'a path opens in this tab')
  assert.ok(pinned.querySelector('button') === null, 'a persistent banner has no dismiss')

  const hostile = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner: m30Banner({ message: '<img src=x onerror=alert(1)> [click](javascript:alert(1))', link: null }) } } : incidental(method, path)))
  const markdown = hostile.$('[data-banner] [data-markdown]')
  assert.ok(markdown.querySelector('img') === null, 'raw HTML stays text')
  assert.match(markdown.textContent, /<img src=x/)
  assert.ok([...markdown.querySelectorAll('a')].every((anchor) => !anchor.hasAttribute('href')), 'a javascript: link gets no href')

  const empty = await mount('/', m30BannerSchema(), (method, path) => (path === '/banner' ? { body: { banner: null } } : incidental(method, path)))
  assert.ok(empty.$('[data-banner]') === null)

  const off = await mount('/', m10Manifest(), incidental)
  assert.equal(off.calls.filter((call) => call.path === '/banner').length, 0, 'no banner request without has_banner')
  assert.ok(off.$('[data-banner]') === null)
})

test('a failed banner read clears the banner, a dropped connection keeps it', async () => {
  const later = async (app) => {
    const now = Date.now
    try {
      Date.now = () => now() + 61_000
      app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
      await sleep(150)
    } finally {
      Date.now = now
    }
  }
  for (const status of [500, 409]) {
    let failing = false
    const app = await mount('/', m30BannerSchema(), (method, path) => {
      if (path !== '/banner') return incidental(method, path)
      return failing ? { status, body: { error: { code: 'x', message: 'No.' } } } : { body: { banner: m30Banner() }, headers: { ETag: '"b1"' } }
    })
    assert.ok(app.$('[data-banner]'), 'shown first')
    failing = true
    await later(app)
    assert.equal(app.headers.filter((call) => call.path === '/banner').length, 2)
    assert.ok(app.$('[data-banner]') === null, `a ${status} clears it`)
  }
  let offline = false
  const app = await mount('/', m30BannerSchema(), (method, path) => {
    if (path !== '/banner') return incidental(method, path)
    if (offline) throw new TypeError('Failed to fetch')
    return { body: { banner: m30Banner() }, headers: { ETag: '"b1"' } }
  })
  offline = true
  await later(app)
  assert.equal(app.headers.filter((call) => call.path === '/banner').length, 2)
  assert.ok(app.$('[data-banner]'), 'a rejected fetch keeps the banner shown')
})

test('a form dialog keeps focus on its first field: its controls don\'t remount as it opens', async () => {
  const noteIt = actionEntry({ name: 'note_it', label: 'Note it', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note' } } } })
  const app = await mount('/resources/articles', withAction(m10Manifest(), noteIt), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Note it'))
  await sleep(50)
  const active = app.dom.window.document.activeElement
  assert.ok(active === app.fieldInput('Note'), `focus is on the Note field, not ${active?.outerHTML.slice(0, 80)}`)
})

test('a second identical action rejection refocuses the invalid field', async () => {
  const noteIt = actionEntry({
    name: 'note_it', label: 'Note it', side_effect: 'mutating', target: 'standalone', placement: ['index'],
    input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note' }, other: { type: 'string', title: 'Other' } } },
  })
  const app = await mount('/resources/articles', withAction(m10Manifest(), noteIt), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') return { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { note: ['Bad note.'] } } } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Note it'))
  await app.type(app.fieldInput('Note'), 'Draft')
  const document = app.dom.window.document
  for (const attempt of [1, 2]) {
    app.fieldInput('Other').focus()
    assert.ok(document.activeElement === app.fieldInput('Other'))
    await app.click(app.$('[role=dialog] button[type=submit]'))
    assert.equal(app.writes().length, attempt)
    assert.ok(document.activeElement === app.fieldInput('Note'), `rejection ${attempt} focuses Note`)
  }
})

test('typing in a field never pulls focus back to the first invalid one', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { required: true }), field('summary', { type: 'string' })] })
  const app = await mount('/resources/articles/new', schema, () => ({ status: 201, body: { data: { id: 7 } } }))
  const save = app.$('form button[type=submit]:not([data-submit])')
  save.focus()
  await app.click(save)
  await sleep(50)
  const document = app.dom.window.document
  const title = app.fieldInput('title')
  assert.ok(document.activeElement === title, 'a failed submit focuses the first invalid field')
  const summary = app.fieldInput('summary')
  summary.focus()
  await app.type(summary, 'A')
  await app.type(summary, 'Ab')
  assert.ok(document.activeElement === summary, 'focus stays where the person types')
  assert.equal(summary.value, 'Ab')
  save.focus()
  assert.ok(document.activeElement === save)
  await app.click(save)
  await sleep(100)
  assert.ok(document.activeElement === title, 'the same client-side rejection refocuses the required field')
})

test('an invalid field is marked invalid and described by its message and help', async () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { required: true, help: 'A short headline.' }),
    field('body', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' } }),
  ] })
  const app = await mount('/resources/articles/new', schema, () => ({ status: 201, body: { data: { id: 7 } } }))
  const document = app.dom.window.document
  const title = app.fieldInput('title')
  assert.equal(title.getAttribute('aria-invalid'), null, 'valid until a submit says otherwise')
  assert.equal(title.getAttribute('aria-required'), 'true')
  await app.submit()
  await sleep(50)
  assert.equal(title.getAttribute('aria-invalid'), 'true')
  const described = title.getAttribute('aria-describedby').split(' ').map((id) => document.getElementById(id)?.textContent)
  assert.ok(described.includes('A short headline.'), described.join('|'))
  assert.ok(described.some((text) => /required/i.test(text ?? '')), described.join('|'))
  const named = document.getElementById(title.getAttribute('aria-labelledby'))
  assert.match(named.textContent, /^title/)
  const markdown = app.$('form textarea')
  const label = document.getElementById(markdown.getAttribute('aria-labelledby'))
  assert.match(label?.textContent ?? '', /^body/, 'the Markdown editor is named by its label')
})

test('help text shows its backticked parts as code', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('prices', { type: 'string' }, { help: 'A CSV of `sku,price` lines.' })] })
  const app = await mount('/resources/articles/new', schema, () => ({ body: { data: {} } }))
  const help = app.dom.window.document.getElementById(app.fieldInput('prices').getAttribute('aria-describedby'))
  assert.equal(help.textContent, 'A CSV of sku,price lines.')
  assert.equal(help.querySelector('code')?.textContent, 'sku,price')
})

test('craft: the error summary is a list of links to the fields, each in the alert\'s tone and underlined', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method) =>
    method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Too long.'], body: ['Bad.'] } } } }
      : recordReply())
  await app.type(app.fieldInput('body'), 'x')
  await app.submit()
  await sleep(100)
  const links = app.$$('[data-error-summary] li button')
  assert.equal(links.length, 2)
  assert.ok(links.every((link) => /\bunderline\b/.test(link.className) && /text-critical/.test(link.className)), 'they look like links')
  assert.match(app.$('[data-error-summary] li').textContent, /Too long\./)
  app.dom.window.document.activeElement.blur()
  await app.click(links[0])
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('title'), 'a link moves to its field')
})

test('craft: the default columns fit their card, the least important stepping aside first', async () => {
  const narrow = (window) => Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 480 })
  const app = await mount('/resources/articles', m12Manifest({}, roundThreeFields()), () => page([roundThreeRow]), { before: narrow })
  const headers = app.$$('thead th').map((th) => th.textContent.trim()).filter(Boolean)
  assert.ok(headers.includes('total') && headers.includes('status'), `the money and the state stay: ${headers}`)
  assert.ok(!headers.includes('domain') && !headers.includes('product'), `plain text goes first: ${headers}`)
  assert.ok(app.$('tbody td[data-label="total"]'), 'the money is in the row')
  assert.match(app.calls.find((call) => isRows(call.path)).path, /domain/, 'the fetch still names every default column')
})

test('craft: the palette marks where each row matches what was typed', async () => {
  const app = await mount('/', m10Manifest(), (method, path) =>
    path.startsWith('/search') ? { body: { data: [{ resource: 'articles', id: 7, title: 'Approvals in practice', subtitle: null }] } } : incidental(method, path))
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  await app.type(app.$('input[role=combobox]'), 'PRO')
  await sleep(400)
  const option = app.$$('[role=option]').find((candidate) => candidate.textContent.includes('Approvals in practice'))
  assert.ok(option, 'the record is offered')
  const marks = [...option.querySelectorAll('mark[data-match]')]
  assert.deepEqual(marks.map((mark) => mark.textContent), ['pro'], 'the match, in the row\'s own case')
})

test('the palette is pinned from the top, so its input stays put as the results shrink', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  const overlay = app.$('[role=dialog]').parentElement
  const classes = overlay.className.split(' ')
  assert.equal(overlay.dataset.placement, 'top')
  assert.ok(classes.includes('items-start') && !classes.includes('sm:items-center') && !classes.includes('items-end'), overlay.className)
  assert.ok(classes.some((name) => /^sm:pt-\[\d+vh\]$/.test(name)), 'a fixed offset from the top')
})

test('SchemaForm sets the field name attribute on standard form controls', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('hours', { type: 'number' }),
    field('price', { type: 'string' }, { kind: 'decimal' }),
    field('budget', { type: 'string' }, { kind: 'decimal', display: { type: 'currency', code: 'USD', minor_units: false } }),
    field('status', { type: 'string', enum: ['open', 'closed'] }),
    field('published', { type: 'boolean' }),
    field('due_date', { type: 'string', format: 'date' }),
    field('notes', { type: 'string' }, { kind: 'text' }),
    field('secret', { type: 'string' }, { write_only: true }),
  ]
  const app = await mount('/resources/articles/new', manifest({ fields }), () => ({ body: { data: [] } }))
  for (const name of ['title', 'hours', 'price', 'budget', 'status', 'published', 'due_date', 'notes', 'secret']) {
    const control = app.$(`form [name="${name}"]`)
    assert.ok(control, `control for ${name} carries name="${name}"`)
  }
})

function dependentForm() {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }),
    field('hub', { type: ['string', 'null'] }),
    field('memo', { type: 'string' }),
  ] })
  const plan = { evaluates_on: ['title'], choices: [{ field: 'hub', depends_on: ['title'] }], derived: [{ name: 'estimate', label: 'Estimate', depends_on: ['title'] }] }
  schema.resources[0].evaluation = { create: plan, update: plan }
  return schema
}

const evaluated = value => ({ today: '2026-03-08', conditions: [], choices: [{ field: 'hub', options: [{ value: 'w', label: 'West' }] }], derived: [{ name: 'estimate', value }] })

test('form evaluation watches only dependencies, retires old requests and preserves other edits', async () => {
  const app = await mount('/resources/articles/new', dependentForm(), (method, path, body) => {
    if (path === '/resources/articles/evaluate') return { body: evaluated(body.data.title), delay: body.data.title === 'slow' ? 800 : 0 }
    return incidental(method, path)
  })
  const output = () => app.$('[data-derived=estimate] output').textContent
  await app.type(app.fieldInput('memo'), 'keep')
  await sleep(320)
  assert.equal(app.writes().length, 0)
  assert.equal(output(), 'Pending')
  await app.type(app.fieldInput('title'), 'slow')
  await sleep(330)
  const signal = app.signals.find(call => call.path.endsWith('/evaluate')).signal
  await app.type(app.fieldInput('title'), 'f')
  assert.ok(signal.aborted)
  await app.type(app.fieldInput('title'), 'fast')
  await sleep(370)
  assert.equal(output(), 'fast')
  await app.type(app.fieldInput('memo'), 'kept')
  await sleep(550)
  assert.equal(output(), 'fast')
  assert.deepEqual(app.writes().map(call => call.body), [{ data: { title: 'slow' } }, { data: { title: 'fast' } }])
  assert.equal(app.fieldInput('memo').value, 'kept')
  assert.equal(app.posted.length, 0)
})

test('form evaluation hydrates once, offers a retry and only flags a choice after success', async () => {
  let tries = 0
  const app = await mount('/resources/articles/records/1/edit', dependentForm(), (method, path) => {
    if (path.endsWith('/evaluate')) return ++tries === 1 ? { status: 500, body: { error: { code: 'internal', message: 'Unavailable' } } } : { body: evaluated('42') }
    if (path === '/resources/articles/records/1') return { body: record({ id: 1, title: 'box', hub: 'east' }) }
    return incidental(method, path)
  })
  const hub = () => app.$('[data-field=hub]')
  assert.doesNotMatch(hub().textContent, /Choose a value offered/)
  await sleep(370)
  assert.equal(tries, 1)
  assert.doesNotMatch(hub().textContent, /Choose a value offered/)
  assert.equal(hub().querySelector('select').value, 'east')
  await app.click(hub().querySelector('button'))
  await sleep(370)
  assert.equal(tries, 2)
  assert.match(hub().textContent, /Choose a value offered/)
  assert.equal(hub().querySelector('select').value, 'east')
  assert.deepEqual(app.writes().map(call => call.body), [{ data: {} }, { data: {} }])
  assert.ok(app.preconditions.every(header => header))
})

test('form evaluation stays out of a section and clearing is explicit', async () => {
  const fields = [field('shop_name', { type: 'string' }), field('note', { type: ['string', 'null'] }, { dependent_options: true })]
  const schema = m17PageSchema([m17Section({ fields })])
  schema.resources = schema.resources.filter(r => r.slug !== 'settings')
  const app = await mount('/pages/ops', schema, m17PageApi({
    section: () => ({ body: m17Settings({ data: { shop_name: 'Shop', note: 'East' } }) }),
    patch: body => ({ body: m17Saved({ data: { shop_name: 'New', note: 'East', ...body } }) }),
  }))
  const hub = () => app.$('form [data-field=note]')
  assert.match(hub().textContent, /East/)
  assert.doesNotMatch(hub().textContent, /Pending/)
  assert.ok(!hub().querySelector('a,select,input'))
  await app.type(app.fieldInput('shop_name'), 'New')
  await sleep(330)
  await app.submit()
  await sleep(100)
  await app.click(hub().querySelector('button'))
  await app.submit()
  assert.deepEqual(app.writes().map(call => call.body), [{ shop_name: 'New' }, { note: null }])
  assert.ok(!app.calls.some(call => call.path.startsWith('/resources/settings')))
})

test('the day review replaces clauses without discarding the draft or resubmitting', async () => {
  const when = val => ({ op: 'eq', col: 'day', val })
  const schema = manifest({ fields: [
    field('day', { type: 'string', format: 'date' }),
    field('title', { type: 'string' }),
    field('memo', { type: 'string' }, { visible_when: when('2026-03-08') }),
  ] })
  schema.today = '2026-03-08'
  const error = {
    code: 'form_day_changed', message: 'Review and submit again.', key: 'refusal.form_day_changed', params: {}, today: '2026-03-09',
    conditions: [{ field: 'memo', visible_when: when('2026-03-09'), visible: true, required: false, readonly: false }],
  }
  const app = await mount('/resources/articles/new', schema, () => ({ status: 409, body: { error } }))
  await app.type(app.fieldInput('day'), '2026-03-09')
  await app.type(app.fieldInput('title'), 'keep')
  assert.ok(!app.$('[data-field=memo]'))
  await app.submit()
  await sleep(100)
  assert.equal(app.writes().length, 1)
  assert.equal(app.fieldInput('title').value, 'keep')
  assert.ok(app.$('[data-field=memo]'))
  await app.type(app.fieldInput('memo'), 'added')
  await app.submit()
  assert.deepEqual(app.headers.filter(c => c.method === 'POST').map(c => c.headers['Backroom-Form-Today']), ['2026-03-08', '2026-03-09'])
  assert.equal(app.writes()[1].body.memo, 'added')
})

for (const next of [true, false]) {
  test('save errors skip hidden, disabled and display-only fields for ' + (next ? 'the next control' : 'the summary'), async () => {
    const schema = manifest({ fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('locked', { type: 'string' }, { writable: false }),
      field('status', { type: 'string' }, { writable: false, panel: 'Status' }),
      field('title', { type: 'string' }),
      field('memo', { type: 'string' }),
      field('note', { type: 'string' }),
    ] })
    schema.resources[0].layout = { wide: true, tabs: [], panels: [{ name: 'Status', tab: null, columns: 1, aside: true, collapsed: false, description: null }] }
    const fields = { hidden: ['Hidden.'], locked: ['Locked.'], status: ['Status.'], ...(next ? { title: ['Title.'] } : {}) }
    const app = await mount('/resources/articles/records/1/edit', schema, (method) => method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields } } }
      : recordReply({ id: 1, title: 'Old', status: 'Live', locked: 'Fixed' }))
    assert.ok(app.fieldInput('locked').disabled)
    assert.ok(!app.$('[data-field=status] input'))
    await app.type(app.fieldInput('title'), 'New')
    app.fieldInput('title').blur()
    await app.submit()
    await sleep(100)
    const summary = app.$('[data-error-summary]')
    assert.equal(summary.children.length, Object.keys(fields).length)
    assert.equal(summary.querySelectorAll('button').length, next ? 1 : 0)
    assert.ok(app.dom.window.document.activeElement === (next ? app.fieldInput('title') : summary.closest('[role=alert]')))

    const memo = app.fieldInput('memo')
    const note = app.fieldInput('note')
    memo.focus()
    await app.type(memo, 'Keep going')
    note.focus()
    await sleep(100)
    assert.ok(app.dom.window.document.activeElement === note, 'leaving a text field must not refocus unchanged errors')
  })
}

test('a create form keeps its Idempotency-Key while the outcome is unknown and takes a new one for anything else', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  schema.resources[0].create_idempotency = true
  schema.today = '2026-03-08'
  let answer = 'offline'
  const app = await mount('/resources/articles/new', schema, (method) => {
    if (method !== 'POST') return { body: record({ id: 7, title: 'b' }) }
    if (answer === 'offline') throw new TypeError('Failed to fetch')
    if (answer === 500) return { status: 500, body: { error: { code: 'server_error', message: 'No.' } } }
    if (answer === 422) return { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Taken.'] } } } }
    return { status: 201, body: written({ id: 7, title: 'b' }) }
  })
  const keys = () => app.headers.filter((call) => call.method === 'POST').map((call) => call.headers['Idempotency-Key'])
  await app.type(app.fieldInput('title'), 'a')
  await app.submit()
  answer = 500
  await app.submit()
  assert.equal(keys().length, 2)
  assert.ok(keys()[0] && keys()[0] === keys()[1], 'a retry of the same values after no reply or a server error reuses the key')
  await app.type(app.fieldInput('title'), 'b')
  answer = 422
  await app.submit()
  assert.notEqual(keys()[2], keys()[1], 'an edited submission takes a new key')
  await app.submit()
  assert.notEqual(keys()[3], keys()[2], 'a refusal is definitive: the same values again are a new create')
  answer = 'offline'
  await app.submit()
  // The person's role changed: the first attempt may have landed all the same.
  app.dom.window.__backroomCache.setRevision('"other"')
  await sleep(100)
  await app.submit()
  assert.equal(keys()[5], keys()[4], 'the same person in the same session reuses the key')
  // Signing in as someone else never does.
  app.dom.window.__backroomCache.setSession('another')
  await sleep(100)
  answer = 201
  await app.submit()
  assert.notEqual(keys()[6], keys()[5], 'another session takes a new key')
  assert.ok(app.headers.filter((call) => call.method === 'POST').every((call) => call.headers['Backroom-Form-Today'] === '2026-03-08'), 'the form day is still sent beside the key')
})

test('a new record saved while the panel changed is opened, and a refusal still shows', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  let refuse = true
  const app = await mount('/resources/articles/new', schema, (method) => {
    if (method !== 'POST') return { body: record({ id: 7, title: 'b' }) }
    if (refuse) return { delay: 200, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }
    return { delay: 200, status: 201, body: written({ id: 7, title: 'b' }) }
  })
  const { setRevision } = app.dom.window.__backroomCache
  const sent = () => app.writes().length
  await app.type(app.fieldInput('title'), 'b')
  void app.submit()
  await waitFor(() => sent() === 1)
  setRevision('"two"')
  await waitFor(() => /Not now\./.test(app.dom.window.document.body.textContent))
  assert.equal(app.fieldInput('title').value, 'b')
  refuse = false
  void app.submit()
  await waitFor(() => sent() === 2)
  setRevision('"three"')
  await waitFor(() => app.dom.window.location.pathname.endsWith('/records/7'))
  assert.ok(toastTexts(app).some((text) => /created/.test(text)))
})

test('an edit saved while the panel changed opens the record, and shows none of what the old rights read', async () => {
  let saved = false
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') {
      setTimeout(() => (saved = true), 300)
      return { delay: 300, body: written(article({ title: 'Read under the old rights' })) }
    }
    if (path === '/resources/articles/records/1') return { ...recordReply(article({ title: 'Hello' })), delay: saved ? 300 : 0 }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  await app.type(app.fieldInput('title'), 'Mine')
  void app.submit()
  await waitFor(() => app.writes().length === 1)
  cache.setRevision('"other"')
  await sleep(150)
  assert.ok(app.$('main form') === null, 'no form to type into while the save may still leave it')
  await waitFor(() => app.dom.window.location.pathname === '/admin/resources/articles/records/1')
  assert.ok(toastTexts(app).some((text) => /Changes saved|saved/i.test(text)))
  assert.doesNotMatch(cache.dump(), /old rights/)
  await waitFor(() => /Hello/.test(app.$('h1')?.textContent ?? ''))
  assert.doesNotMatch(app.dom.window.document.body.textContent, /old rights/)
})

test('an edit or a duplicate refused while the panel changed starts over and says why', async () => {
  for (const path of ['/resources/articles/records/1/edit', '/resources/articles/new?from=1']) {
    const app = await mount(path, m9Manifest(), (method, asked) => {
      if (method === 'PATCH' || method === 'POST') return { delay: 200, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }
      if (asked === '/resources/articles/records/1/duplicate') return { body: { data: { title: 'Hello' }, labels: {}, title: 'Hello', omitted: [] } }
      if (asked === '/resources/articles/records/1') return recordReply(article({ title: 'Hello' }))
      return incidental(method, asked)
    })
    await waitFor(() => app.fieldInput('title'))
    await app.type(app.fieldInput('title'), 'Mine')
    void app.submit()
    await waitFor(() => app.writes().length === 1)
    cacheApi(app).setRevision('"other"')
    await waitFor(() => toastTexts(app).some((text) => /Not now\./.test(text)))
    await waitFor(() => app.fieldInput('title')?.value === 'Hello')
    assert.doesNotMatch(app.$('main').textContent, /Not now/, 'the form that started over has nothing wrong with it')
  }
})

test('an edit of a record that changed says so, however the panel changes meanwhile', async () => {
  // The panel changes before the refusal, or while the latest record is read for it.
  for (const late of [false, true]) {
    let refused = false
    const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
      if (method === 'PATCH') {
        refused = true
        return { delay: late ? 0 : 200, status: 409, body: { error: { code: 'record_changed', message: 'This record changed.' } } }
      }
      if (path === '/resources/articles/records/1') return { ...recordReply(article({ title: 'Hello' })), delay: refused ? 200 : 0 }
      return incidental(method, path)
    })
    const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path === '/resources/articles/records/1').length
    await app.type(app.fieldInput('title'), 'Mine')
    const before = reads()
    void app.submit()
    await waitFor(() => (late ? reads() > before : app.writes().length === 1))
    cacheApi(app).setRevision('"other"')
    await waitFor(() => toastTexts(app).some((text) => /Could not save.*This record changed\./.test(text)))
    await waitFor(() => app.fieldInput('title')?.value === 'Hello')
  }
})

test('an edit saved while the new rights hide the record says so on the list', async () => {
  let hidden = false
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') return { delay: 300, body: written(article({ title: 'Mine' })) }
    if (path === '/resources/articles/records/1') return hidden ? { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } } : recordReply(article({ title: 'Hello' }))
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Mine')
  void app.submit()
  await waitFor(() => app.writes().length === 1)
  hidden = true
  cacheApi(app).setRevision('"other"')
  await waitFor(() => app.dom.window.location.pathname === '/admin/resources/articles')
  assert.ok(toastTexts(app).some((text) => /You can no longer view this record/.test(text)))
})

test('a duplicate saved while the panel changed opens the new record, with no form meanwhile', async () => {
  const app = await mount('/resources/articles/new?from=1', m9Manifest(), (method, path) => {
    if (method === 'POST') return { delay: 300, status: 201, body: written(article({ id: 7 })) }
    if (path === '/resources/articles/records/1/duplicate') return { body: { data: { title: 'Hello' }, labels: {}, title: 'Hello', omitted: [] } }
    if (path === '/resources/articles/records/7') return recordReply(article({ id: 7 }))
    return incidental(method, path)
  })
  await waitFor(() => app.fieldInput('title'))
  await app.type(app.fieldInput('title'), 'Mine')
  void app.submit()
  await waitFor(() => app.writes().length === 1)
  cacheApi(app).setRevision('"other"')
  await sleep(150)
  assert.ok(app.$('main form') === null)
  await waitFor(() => app.dom.window.location.pathname === '/admin/resources/articles/records/7')
})

test('a resource that takes no create key gets no Idempotency-Key header', async () => {
  const app = await mount('/resources/articles/new', manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] }), createdAs({ data: { id: 7 } }))
  await app.type(app.fieldInput('title'), 'a')
  await app.submit()
  const posts = app.headers.filter((call) => call.method === 'POST')
  assert.equal(posts.length, 1)
  assert.ok(!('Idempotency-Key' in posts[0].headers))
})

test('fixing one invalid field clears its error on edit and does not yank focus back to an earlier error on blur', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('first', { type: 'string', minLength: 1 }, { required: true }),
      field('second', { type: 'string', minLength: 1 }, { required: true }),
      field('third', { type: 'string', minLength: 1 }, { required: true }),
    ],
  })
  const app = await mount('/resources/articles/new', schema, createdAs({ data: { id: 9 } }))
  // Submit empty -> focuses first invalid field.
  await app.submit()
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('first'))
  // Fix first, then skip second and fix third: error clears while typing, and blurring third leaves focus off second.
  await app.type(app.fieldInput('first'), 'ok')
  assert.doesNotMatch(app.$('[data-field=first]').textContent, /required/i, 'local error clears on edit')
  const third = app.fieldInput('third')
  third.focus()
  await app.type(third, 'also ok')
  assert.doesNotMatch(app.$('[data-field=third]').textContent, /required/i)
  third.dispatchEvent(new app.dom.window.FocusEvent('blur', { bubbles: true }))
  await sleep(30)
  assert.ok(app.dom.window.document.activeElement !== app.fieldInput('second'), 'blur must not yank focus backwards to an earlier error')
})

test('a shadow-root field element with step=1 blocks submission on fractional input like 3.5', async () => {
  const tag = 'test-stock-shadow'
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('stock', { type: 'integer', minimum: 0 }, { element: tag }),
    ],
  })
  const app = await mount('/resources/articles/new', schema, createdAs({ data: { id: 10 } }), {
    bootstrap: { extensions: [{ id: 'demo', elements: [tag], stylesheets: [] }] },
    before: (window) => {
      class StockEl extends window.HTMLElement {
        constructor() {
          super()
          this.attachShadow({ mode: 'open' })
          const input = window.document.createElement('input')
          input.type = 'number'
          input.min = '0'
          input.step = '1'
          this.shadowRoot.append(input)
        }
      }
      window.customElements.define(tag, StockEl)
    },
  })
  await waitFor(() => app.$(tag))
  const input = app.$(tag).shadowRoot.querySelector('input')
  input.value = '3.5'
  await app.submit()
  assert.equal(app.writes().length, 0, 'fractional value in shadow DOM must block form submit')
  assert.match(app.$('[data-field=stock]').textContent, /whole number/i)
})
