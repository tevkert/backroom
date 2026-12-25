// SPA tests: lists, filters, views, columns, search, export and selection.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { countOf, incidental, isCount, listBody, mount, page, shellRead, sleep, test, testUrl } from './harness.mjs'
import { LOW, TRASHED_AT, addFilter, article, atRect, bare, cacheApi, card, cityLink, cityReads, completed, dx2Fields, dx2Rows, entry, field, filterPanel, fine, fixture, fmt, group, heading, hover, isRows, listPage, lists, m10Manifest, m12Manifest, m19bChoose, m28bLinked, m31Api, m31Bar, m31Key, m31Manifest, m31Trigger, m8Manifest, m9Manifest, manifest, metricItem, metricSummary, panelButton, press, recordReply, resourceEntry, roundThreeFields, roundThreeRow, rows3, rowsOf, ruBootstrap, shellFirst, tableData, trashFromRecord, trashSchema, valueCard, waitFor, widgetItem, widgetSlot, withCount, withDashboard, withTrash, written } from './fixtures.mjs'

test('a slow earlier search never replaces a newer one', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('title', { type: 'string' }, { searchable: true, show_in_list: true })] })
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('q=old')) return { body: { data: [{ id: 1, title: 'old' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 600 }
    return { body: { data: [{ id: 2, title: 'new' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'old')
  await sleep(250)
  await app.type(search, 'new')
  await sleep(800)
  const cells = app.$$('tbody td').map((cell) => cell.textContent)
  assert.ok(cells.includes('new') && !cells.includes('old'), cells.join(','))
})

test('opening a list loads at once; only typing is debounced', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('title', { type: 'string' }, { searchable: true, show_in_list: true })] })
  const app = await mount('/', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/') ? { body: { data: [{ id: 1, title: 'a' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path))
  const lists = () => app.calls.filter((call) => isRows(call.path)).length
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles').click()
  await sleep(40)
  assert.equal(lists(), 1, 'the list is requested right away')

  const search = app.$('input[aria-label="Search"]')
  for (const text of ['h', 'he', 'hel', 'hell', 'hello']) await app.type(search, text)
  await sleep(400)
  assert.equal(lists(), 2, 'fast typing sends one request')
})

test('"New" follows the actor’s abilities, not the store', async () => {
  const app = await mount('/resources/articles', m8Manifest({ abilities: { create: false, update: false, delete: false } }), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  assert.equal(app.button('New article'), undefined)
})

test('a sort click keeps the focus on its header button, and the column says how it is sorted', async () => {
  const app = await mount('/resources/articles', m8Manifest(), withCount((method, path) => (isRows(bare(path)) ? listPage([{ id: 1, title: 'a' }]) : incidental(method, path)), 1))
  const before = app.$('button[aria-label="Sort by title"]')
  before.focus()
  await app.click(before)
  assert.equal(lists(app).at(-1), '/resources/articles?sort=title')
  assert.ok(app.$('button[aria-label="Sort by title"]') === before, 'the header wasn\'t remounted')
  assert.ok(app.dom.window.document.activeElement === before, 'the focus stays on the button')
  assert.equal(before.closest('th').getAttribute('aria-sort'), 'ascending')
})

test('the modal summarizes targets, asks its question, and reports the response', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method) =>
    method === 'POST'
      ? { body: completed({ result: { published: 2 }, message: 'Published 2 articles.', tone: 'positive', visit: null, download: { name: 'report.csv', url: '/files/report.csv' } }) }
      : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }, {
    before: (window) => {
      window.open = () => null
    },
  })
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Publish'))
  const dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /Applies to 2 articles/)
  assert.match(dialog.textContent, /· First/)
  assert.match(dialog.textContent, /Changes 2 articles\./)
  assert.match(dialog.textContent, /Publish these articles\?/)
  await app.click([...dialog.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  assert.deepEqual(app.writes()[0].body, { target_ids: ['1', '2'], input: {} })
  assert.match(app.$('[role=dialog]').textContent, /Published 2 articles\./)
  const link = [...app.$('[role=dialog]').querySelectorAll('a')].find((anchor) => anchor.textContent.includes('Download report.csv'))
  assert.equal(link?.getAttribute('href'), '/files/report.csv')
})

test('a dynamic-scope resource refetches before trusting a stored count', async () => {
  let counts = 0
  const app = await mount('/resources/articles', m12Manifest({ scope_dynamic: true }), (method, path) => {
    if (path.startsWith('/resources/articles/count')) return { body: { total: ++counts, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  await sleep(100)
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard').click()
  await sleep(100)
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles').click()
  await sleep(200)
  assert.equal(counts, 2, 'revalidated on return')
  assert.equal(app.$('[data-count-badge]').textContent, '2')
})

test('the Columns menu reads storage before the first render, locks the title, and resets', async () => {
  const before = (window) => window.localStorage.setItem('backroom:columns:user:1:articles', JSON.stringify({ on: ['notes'], off: ['status'] }))
  const app = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello', notes: 'n' }]), { before })
  const headers = () => app.$$('thead th').map((th) => th.textContent.trim()).filter((text) => text && text !== 'Row actions')
  assert.deepEqual(headers(), ['title', 'notes'])
  assert.match(rowsOf(app)[0], /fields=title%2Cnotes%2Cid/)
  await app.click(app.button('Columns'))
  const title = app.$('[data-columns-menu] input[aria-label="title"]')
  assert.ok(title.disabled && title.checked, 'the title is always on')
  await app.click(app.button('Reset'))
  assert.deepEqual(headers(), ['title', 'status'])
  assert.equal(app.dom.window.localStorage.getItem('backroom:columns:user:1:articles'), null)

  const broken = (window) => {
    for (const method of ['getItem', 'setItem', 'removeItem']) Object.defineProperty(window.Storage.prototype, method, { value() { throw new Error('denied') } })
  }
  const safe = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello' }]), { before: broken })
  assert.ok(safe.$('thead'), 'unavailable storage falls back to the defaults')

  const columnsOnly = m12Manifest({}, [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { show_in_list: true }),
    field('notes', { type: 'string' }, { list_optional: true }),
  ])
  columnsOnly.resources[0].capabilities.searchable = false
  const only = await mount('/resources/articles', columnsOnly, () => page([{ id: 1, title: 'Hello' }]))
  assert.ok(only.button('Columns'), 'the toolbar shows for a columns-only resource')
})

test('an actor who reads the title but not the key never sends the key in fields', async () => {
  const schema = m12Manifest({}, [field('title', { type: 'string' }, { show_in_list: true })])
  const app = await mount('/resources/articles', schema, () => page([{ title: 'Hello' }]))
  assert.match(rowsOf(app)[0], /fields=title&/)
  const none = m12Manifest({}, [])
  none.resources[0].title_field = null
  const empty = await mount('/resources/articles', none, () => page([]))
  assert.doesNotMatch(rowsOf(empty)[0], /fields=/, 'omitted when nothing is selectable')
})

// --- list regressions ---------------------------------------------------------------------------

test('a write to one resource never strands another resource\'s loading list', async () => {
  const app = await mount('/resources/articles', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') return { status: 204, body: '', delay: 200 }
    if (isRows(path, 'comments')) return { body: { data: [{ id: 5, text: 'Nice post', article_id: 1 }], page: 1, per_page: 25, total: null, has_more_exact: true, total_exact: false, labels: {}, has_more: false }, delay: 500 }
    return { body: { data: [article()], page: 1, per_page: 25, total: null, has_more_exact: true, total_exact: false, labels: {}, has_more: false } }
  })
  await app.click(app.$('tbody button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  // Confirm, and open Comments while the delete is still on its way.
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete').click()
  await sleep(20)
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Comments').click()
  await sleep(900)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/comments')
  assert.match(app.$('main tbody')?.textContent ?? '', /Nice post/, 'the comments list rendered after the articles delete landed')
})

test('a titled inferred resource starts with the key off, and the Columns menu turns it on', async () => {
  const schema = m12Manifest()
  schema.resources[0].fields[0]['x-admin'].show_in_list = true
  const app = await mount('/resources/articles', schema, () => page([{ id: 1, title: 'Hello', status: 'draft' }]))
  const headers = () => app.$$('thead th').map((th) => th.textContent.trim()).filter((text) => text && text !== 'Row actions')
  assert.ok(!headers().includes('id'), `the key starts off: ${headers()}`)
  await app.click(app.button('Columns'))
  const id = app.$('[data-columns-menu] input[aria-label="id"]')
  assert.ok(id, 'the key is offered')
  assert.equal(id.checked, false, 'the menu agrees with the table')
  id.click()
  await sleep(200)
  assert.ok(headers().includes('id'), `the key shows once turned on: ${headers()}`)
  assert.equal(app.$('[data-columns-menu] input[aria-label="id"]').checked, true)
  id.click()
  await sleep(200)
  assert.ok(!headers().includes('id'), 'and turns off again')
})

test('a boolean named filter labels each value on its own', async () => {
  const filters = [{ name: 'paid', label: 'Paid', help: null, input_schema: { type: 'boolean', title: 'Paid', oneOf: [{ const: true, title: 'Paid up' }] } }]
  const app = await mount('/resources/articles', m12Manifest({ filters }), () => page([{ id: 1, title: 'Hello' }]))
  await addFilter(app, 'Paid')
  const options = [...filterPanel(app).querySelectorAll('[data-segmented] button')].map((option) => option.textContent)
  assert.deepEqual(options, ['Paid up', 'No', 'Any'])
})

test('a poll that started before a write is discarded; the refetch renders the post-write data', async () => {
  let written = false
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ poll: 5 })]
  const card = (path) => path.startsWith('/metrics/articles/awaiting')
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') {
      written = true
      return { status: 204, body: '' }
    }
    if (path === '/metrics/articles') return { body: { data: [metricItem({ value: written ? 2 : 3, computed_at: '2026-12-03T10:00:01Z' })] } }
    // The poll leaves before the write and lands after it, claiming a newer `computed_at`.
    if (card(path) && !written) return { body: { data: metricItem({ value: 3, computed_at: '2026-12-03T10:00:09Z' }) }, delay: 2000 }
    if (card(path)) return { body: { data: metricItem({ value: 2, computed_at: '2026-12-03T10:00:05Z' }) } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const cardCalls = () => app.calls.filter((call) => card(call.path)).length
  for (let waited = 0; cardCalls() === 0 && waited < 7000; waited += 50) await sleep(50)
  assert.equal(cardCalls(), 1, 'the poll is in flight')
  await app.click(app.$$('tbody button[aria-label="Open row menu"]')[0])
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  assert.ok(written, 'the write went through while the poll was in flight')
  await sleep(2200)
  // The strip's one refetch carries the card (a card read only through the strip never refetches on its own).
  assert.equal(cardCalls(), 1, 'the pre-write poll is dropped, never joined to the refetch')
  assert.equal(app.calls.filter((call) => call.path === '/metrics/articles').length, 2, 'the strip refetched once')
  assert.equal(app.$('[data-slot="metric:articles:awaiting"] .tracking-tight').textContent, '2', 'the post-write value; the pre-write poll never lands')
})

test('the range beside the pager waits for its own rows when the new total lands first', async () => {
  const rows = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    const found = path.includes('q=')
    if (isCount(path)) return countOf(found ? 4 : 30)
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: found ? rows.slice(0, 4) : rows, page: 1, per_page: 25, total: found ? 4 : 30, has_more: !found, has_more_exact: true, total_exact: true, labels: {} }, delay: found ? 600 : 0 }
  })
  const status = () => app.$('[data-list-status]').textContent
  assert.equal(status(), '1–25 of 30')
  await app.type(app.$('input[aria-label="Search"]'), 'row')
  assert.ok(await waitFor(() => app.calls.some((call) => isCount(call.path) && call.path.includes('q='))))
  await sleep(150)
  assert.ok(app.$('tbody[data-swap]').hasAttribute('inert'), 'the old rows are still shown')
  assert.equal(status(), '1–25 of 30', 'never "1–25 of 4"')
  assert.ok(await waitFor(() => status() === '1–4 of 4'))
})

test('the range beside the pager waits for its rows after a write too, when the count lands first', async () => {
  let wrote = false
  const rows = [{ id: 1, title: 'a' }, { id: 2, title: 'b' }, { id: 3, title: 'c' }]
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (isCount(path)) return countOf(wrote ? 2 : 3)
    if (shellRead(method, path)) return incidental(method, path)
    return { body: listBody(wrote ? rows.slice(1) : rows), delay: wrote ? 500 : 0 }
  })
  const status = () => app.$('[data-list-status]').textContent
  assert.equal(status(), '1–3 of 3')
  wrote = true
  app.dom.window.__backroomCache.afterWrite('articles')
  await sleep(250)
  assert.equal(status(), '1–3 of 3', 'never "1–3 of 2"')
  assert.ok(await waitFor(() => status() === '1–2 of 2'))
})

test('the range beside the pager leaves out a total its rows go past', async () => {
  let wrote = false
  const rows = Array.from({ length: 30 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    const second = path.includes('page=2')
    if (isCount(path)) return countOf(wrote ? 28 : 30)
    if (shellRead(method, path)) return incidental(method, path)
    if (wrote === 'fails') return { status: 500, body: { error: { code: 'internal', message: 'Down.' } } }
    return { body: listBody(second ? rows.slice(25) : rows.slice(0, 25), { page: second ? 2 : 1, total: 30 }), delay: wrote ? 500 : 0 }
  })
  const status = () => app.$('[data-list-status]').textContent
  const cache = app.dom.window.__backroomCache
  app.$('button[aria-label="Next page"]').click()
  assert.ok(await waitFor(() => status() === '26–30 of 30'))
  app.$('button[aria-label="Previous page"]').click()
  assert.ok(await waitFor(() => status() === '1–25 of 30'))
  wrote = true
  cache.afterWrite('articles')
  assert.ok(await waitFor(() => status() === '1–25 of 28'))
  // Page 2 comes from the cache, as it was before the write.
  app.$('button[aria-label="Next page"]').click()
  await sleep(150)
  assert.equal(status(), '26–30', 'never "26–30 of 28"')
  await sleep(600)
  // A refresh that fails keeps the rows, and the count may be newer.
  wrote = 'fails'
  cache.afterWrite('articles')
  await sleep(300)
  assert.equal(status(), '26–30')
})

test('a list from a previous query stays frozen: inert rows that keep their look, Next waits, and the footer keeps their range, dimmed', async () => {
  const rows = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (isCount(path)) return countOf(30)
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('page=2')) return { body: { data: rows.slice(0, 5).map((row) => ({ ...row, id: row.id + 25 })), page: 2, per_page: 25, total: 30, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 300 }
    return { body: { data: rows, page: 1, per_page: 25, total: 30, has_more: true, has_more_exact: true, total_exact: true, labels: {} } }
  })
  app.$('button[aria-label="Next page"]').click()
  // Wait on the frozen state itself (the next page is held for 300 ms), not on a fixed sleep.
  const status = () => app.$('[data-list-status]')
  await waitFor(() => app.$('tbody[data-swap]')?.getAttribute('aria-busy') === 'true')
  assert.equal(status().textContent, '1–25 of 30', 'the range of the rows on screen')
  assert.ok(status().classList.contains('stale-change'), 'dimmed with them')
  assert.equal(app.$('[data-stale-status]').textContent, 'Updating results', 'a screen reader still hears it')
  const body = app.$('tbody[data-swap]')
  assert.equal(body.getAttribute('aria-busy'), 'true')
  assert.ok(body.hasAttribute('inert'), 'no selection or row menu from previous rows: their body is inert')
  assert.ok(app.$$('tbody input[type=checkbox]').every((box) => !box.disabled), 'the boxes keep their look (not greyed out)')
  assert.ok(app.$$('tbody button[aria-label="Open row menu"]').every((button) => !button.disabled), 'and so do the row menus')
  assert.equal(app.$('button[aria-label="Next page"]').disabled, true)
  await waitFor(() => app.$('tbody[data-swap]')?.getAttribute('aria-busy') !== 'true')
  assert.ok(app.$('tbody[data-swap]').getAttribute('aria-busy') === null)
  assert.match(app.$('tbody').textContent, /row 1/)
  assert.equal(status().textContent, '26–30 of 30')
  assert.ok(!status().classList.contains('stale-change'))
})

// --- Bounded recovery, conflicts, metric order, fresh reads -------------------------------------

test('a list and its count both denied recover once, keep both denials, and never loop', async () => {
  let denied = false
  const no = { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (denied && path.startsWith('/resources/articles')) return no
    if (path.startsWith('/resources/articles/count')) return { body: { total: 1, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  const cache = cacheApi(app)
  const lists = () => app.calls.filter((call) => /^\/resources\/articles\?/.test(call.path)).length
  const counts = () => app.calls.filter((call) => call.path.startsWith('/resources/articles/count')).length
  const [listsBefore, countsBefore] = [lists(), counts()]
  denied = true
  // The count (an abortable read) asks again and is denied: it triggers the clear.
  await cache.invalidate({ kind: 'count', resource: 'articles' })
  await sleep(400)
  assert.equal(counts(), countsBefore + 1, 'the denied count is not asked again')
  assert.equal(lists(), listsBefore + 1, 'the list restarts once, in the recovery pass, and its 403 restarts nothing')
  const denials = cache.errorStatuses().filter(([, status]) => status === 403).map(([key]) => key[0])
  assert.ok(denials.includes('count'), `the count that triggered the clear keeps its denial (${denials})`)
  assert.ok(denials.includes('list'), `the list keeps its denial (${denials})`)
  await sleep(300)
  assert.equal(lists() + counts(), listsBefore + countsBefore + 2, 'bounded: nothing more')
})

test('portable patterns read the same as in Rust', () => {
  for (const { source, accept, reject } of fixture('patterns.json')) {
    const pattern = new RegExp(source, 'u')
    for (const text of accept) assert.ok(pattern.test(text), `${source} accepts ${text}`)
    for (const text of reject) assert.ok(!pattern.test(text), `${source} rejects ${text}`)
  }
})

test('index rows move to trash with Undo, and Deleted rows offer no Edit or Delete', async () => {
  const app = await mount('/resources/articles', trashSchema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
    if (method === 'POST') return { body: completed({ message: 'Restored 1 record.' }) }
    const deleted = /[?&]trashed=only/.test(path)
    return { body: { data: [{ id: 1, title: 'Row' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: { 1: deleted ? { '@restore': null } : {} } } }
  })
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const live = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  assert.ok(live.includes('Edit') && live.includes('Move to trash'), JSON.stringify(live))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Move to trash')))
  const confirm = [...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Move to trash')
  confirm.click()
  await sleep(100)
  assert.match(app.dom.window.document.body.textContent, /Moved to trash/)
  await app.click(app.button('Undo'))
  await sleep(100)
  assert.ok(
    app.writes().some((write) => write.method === 'POST' && write.path === '/resources/articles/actions/@restore' && write.body.target_ids[0] === '1' && write.body.if_trashed_at === TRASHED_AT),
    JSON.stringify(app.writes()),
  )

  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Deleted'))
  await sleep(100)
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const deleted = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  assert.ok(deleted.includes('Restore'), JSON.stringify(deleted))
  assert.ok(!deleted.includes('Edit') && !deleted.some((label) => /Delete|trash/.test(label)), JSON.stringify(deleted))
})

test('the trash toggle is in the toolbar before the rows arrive', async () => {
  const app = await mount('/resources/articles', withTrash(m10Manifest()), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 400 }), { settle: 0 })
  for (let waited = 0; !app.$('tbody[data-pending]') && waited < 300; waited += 5) await sleep(5)
  assert.ok(app.$('tbody[data-pending]'), 'the rows are still pending')
  const toggle = app.$('[data-toolbar] [role=tablist][aria-label=Records]')
  assert.ok(toggle, 'the toggle is painted with the toolbar')
  await sleep(500)
  assert.equal(app.$('[data-toolbar] [role=tablist][aria-label=Records]'), toggle, 'the same node stays put when the rows land')
})

test('the Deleted toggle follows the trash listing, and Restore and Delete permanently follow their actions', async () => {
  // An actor who may read the trash but is offered neither lifecycle action (a policy that hides
  // trashed records from the run's own `Get`): the trash is still theirs to browse.
  const schema = trashSchema()
  schema.resources[0].actions = []
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const deleted = /[?&]trashed=only/.test(path)
    return { body: { data: [{ id: 1, title: deleted ? 'Gone' : 'Row' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: { 1: {} }, ...(deleted ? { trashed: [1] } : {}) } }
  })
  assert.ok(app.$('[data-toolbar] [role=tablist][aria-label=Records]'), 'the toggle shows')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Deleted'))
  await waitFor(() => app.$('tbody tr[data-trashed]'))
  assert.ok(app.calls.some((call) => call.path.startsWith('/resources/articles?') && call.path.includes('trashed=only')), 'the trash is listed')
  const menu = app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]')
  if (menu) await app.click(menu)
  const offered = [...app.$$('button'), ...app.$$('[role=menuitem]')].map((node) => node.textContent.trim())
  assert.ok(!offered.some((label) => /^(Restore|Delete permanently)/.test(label)), JSON.stringify(offered))

  // Without the trash listing there's no toggle, even with Restore offered.
  const live = trashSchema()
  live.resources[0].list_query = null
  const other = await mount('/resources/articles', live, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : { body: { data: [{ id: 1, title: 'Row' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  assert.ok(!other.$('[role=tablist][aria-label=Records]'), 'no toggle')
})

test('Undo after a move to trash restores through the write path, which refetches the list', async () => {
  let restored = false
  const app = await mount('/resources/articles', withTrash(m10Manifest()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
    if (method === 'POST') {
      restored = true
      return { body: completed({ message: 'Restored 1 record.' }) }
    }
    return { body: { data: restored ? rows3() : rows3().slice(1), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Move to trash')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Move to trash'))
  const lists = () => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith('/resources/articles?')).length
  const before = lists()
  await app.click(app.button('Undo'))
  assert.ok(lists() > before, 'the restore refetched the list (afterWrite)')
  assert.match(app.$('tbody').textContent, /First/)
})

test('Undo is offered only when the delete names its trash', async () => {
  for (const path of ['/resources/articles', '/resources/articles/records/1']) {
    const app = await mount(path, withTrash(m9Manifest()), (method, asked) => {
      if (shellRead(method, asked)) return incidental(method, asked)
      if (method === 'DELETE') return { status: 204, body: '' }
      if (asked === '/resources/articles/records/1') return recordReply()
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    if (path === '/resources/articles') {
      await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
      await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Move to trash')))
      ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Move to trash').click()
    } else {
      await trashFromRecord(app)
    }
    await sleep(150)
    assert.match(app.dom.window.document.body.textContent, /Moved to trash/, path)
    assert.equal(app.button('Undo'), undefined, `${path}: no Undo without Backroom-Trashed-At`)
  }
})

test('rows frozen while All and Deleted switch keep their own trashed state and don\'t open', async () => {
  for (const [start, target, frozenTrashed] of [['/resources/articles', 'Deleted', false], ['/resources/articles?trashed=only', 'All', true]]) {
    const opened = []
    const app = await mount(start, withTrash(m10Manifest()), (method, path) => {
      const deleted = /[?&]trashed=only/.test(path)
      if (path.startsWith('/resources/articles/count')) return countOf(3)
      if (path.startsWith('/resources/articles/views')) return { body: { data: [] } }
      const first = start.includes('trashed') === deleted
      if (shellRead(method, path)) return incidental(method, path)
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...(deleted ? { row_actions: { 1: { '@restore': null }, 2: { '@restore': null }, 3: { '@restore': null } } } : {}) }, delay: first ? 0 : 500 }
    }, { before: (window) => { window.open = (...args) => opened.push(args) } })
    await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === target))
    await sleep(50)
    const row = app.$$('tbody tr')[0]
    assert.ok(row, `${start}: the previous rows stay while ${target} loads`)
    assert.equal(row.hasAttribute('data-trashed'), frozenTrashed, `${start}: a frozen row keeps its own trashed state`)
    const link = row.querySelector('a')
    assert.ok(row.closest('tbody').hasAttribute('inert'), `${start}: frozen rows are inert (no click, middle-click or key reaches them)`)
    assert.match(link.getAttribute('href') ?? '', /\/admin\/resources\/articles\/records\/1/, `${start}: a frozen title keeps its link and its look`)
    const where = app.dom.window.location.pathname + app.dom.window.location.search
    link.click()
    row.querySelector('td:last-child')?.click()
    for (const element of [link, row]) element.dispatchEvent(new app.dom.window.MouseEvent('auxclick', { bubbles: true, button: 1 }))
    await sleep(50)
    assert.equal(app.dom.window.location.pathname + app.dom.window.location.search, where, `${start}: a frozen row doesn't open`)
    assert.deepEqual(opened, [], `${start}: nor in a new tab`)
    await sleep(600)
    const landed = app.$$('tbody tr')[0]
    assert.equal(landed.hasAttribute('data-trashed'), !frozenTrashed, `${start}: the new rows carry the new state`)
    assert.equal(/trashed=1/.test(landed.querySelector('a').getAttribute('href')), !frozenTrashed, `${start}: and their own links`)
  }
})

test('a structured result renders in the success panel in a bounded area', async () => {
  const view = { data: { kind: 'table', columns: [{ key: 'p', label: 'Product', cell: { type: 'record', resource: 'articles' } }, { key: 'n', label: 'Short by', cell: { type: 'number', format: fmt.number() } }], rows: [['1', 4], [null, 2]], empty_text: null }, records: { articles: { 1: { title: 'Blue mug', link: true } } } }
  const app = await mount('/resources/articles', m10Manifest(), (method) =>
    method === 'POST' ? { body: completed({ message: '2 products are short.', view }) } : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  await app.click(app.$('main button[aria-label="More"]'))
  // A read-only action with no input runs on its menu item, with no question.
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Import feed'))
  assert.equal(app.writes().length, 1)
  const area = app.$('[role=dialog] [data-result-view]')
  assert.match(area.className, /max-h-\[60vh\]/)
  assert.match(area.textContent, /Blue mug/)
  assert.match(area.textContent, /Short by/)
})

test("saved columns fall back to the key from before panels on main only, and a new choice replaces it", async () => {
  const legacy = (window) => window.localStorage.setItem('backroom:columns:user:1:articles', JSON.stringify({ on: ['notes'], off: ['status'] }))
  const headers = (app) => app.$$('thead th').map((th) => th.textContent.trim()).filter((text) => text && text !== 'Row actions')

  const main = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello', notes: 'n' }]), { before: legacy })
  assert.deepEqual(headers(main), ['title', 'notes'], 'main reads the old key')
  await main.click(main.button('Columns'))
  await main.click(main.button('Reset'))
  assert.equal(main.dom.window.localStorage.getItem('backroom:columns:user:1:articles'), null, 'the old key goes')
  assert.equal(main.dom.window.localStorage.getItem('backroom:main:columns:user:1:articles'), null)

  const support = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello', notes: 'n' }]), {
    bootstrap: { panel: 'support' },
    before: legacy,
  })
  assert.deepEqual(headers(support), ['title', 'status'], "another panel never reads main's old choice")
  assert.ok(support.dom.window.localStorage.getItem('backroom:columns:user:1:articles'), 'and leaves it alone')
})

test('menu_order and link labels follow the viewer\'s language', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Billing: 'Счета', Content: 'Контент', People: 'Люди', Visit: 'Перейти' } }
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('site', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'url' }, hints: { link_label: 'Visit' } }),
  ], panel: { menu_order: ['Billing', 'Content'] } })
  schema.resources[0].group = 'Content'
  schema.resources.push(
    resourceEntry({ ...schema.resources[0], slug: 'users', label: 'User', plural_label: 'Users', group: 'People' }),
    resourceEntry({ ...schema.resources[0], slug: 'invoices', label: 'Invoice', plural_label: 'Invoices', group: 'Billing' }),
  )
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return { body: { data: [{ id: 1, site: 'https://example.com' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { bootstrap: ruBootstrap })
  const headings = app.$$('nav h4, nav [data-section-title], nav p').map((heading) => heading.textContent.trim()).filter((text) => ['Счета', 'Контент', 'Люди'].includes(text))
  assert.deepEqual(headings, ['Счета', 'Контент', 'Люди'], 'the order holds in Russian')
  assert.ok(app.$$('main a').some((link) => link.textContent === 'Перейти'), 'the link label is translated')
})

test('the sidebar shows the menu_order groups first, in order', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false })], panel: { menu_order: ['Billing', 'Content'] } })
  schema.resources[0].group = 'Content'
  schema.resources.push(
    resourceEntry({ ...schema.resources[0], slug: 'users', label: 'User', plural_label: 'Users', group: 'People' }),
    resourceEntry({ ...schema.resources[0], slug: 'invoices', label: 'Invoice', plural_label: 'Invoices', group: 'Billing' }),
  )
  const app = await mount('/', schema, incidental)
  const headings = app.$$('nav h4, nav [data-section-title], nav p').map((heading) => heading.textContent.trim()).filter((text) => ['Billing', 'Content', 'People'].includes(text))
  assert.deepEqual(headings, ['Billing', 'Content', 'People'])
})

test('a filterable via field filters by equality only', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('country', { type: ['string', 'null'] }, { writable: false, filterable: true, show_in_list: true, via: { resource: 'suppliers', field: 'supplier_id', hops: 1 } }),
    ],
  })
  const app = await mount('/resources/articles', schema, () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await addFilter(app, 'country')
  assert.ok(filterPanel(app).querySelector('[data-mode-switch]') === null, 'no contains')
  assert.ok(panelButton(app, 'Is empty') === undefined, 'no empty or present')
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  await app.type(input, 'FR')
  await press(app, 'Enter', input)
  assert.equal(lists(app).at(-1), '/resources/articles?filter%5Bcountry%5D%5Beq%5D=FR')
})

test('a yes/no via field offers "is" once', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('supplier_active', { type: ['boolean', 'null'] }, { kind: 'bool', writable: false, filterable: true, show_in_list: true, via: { resource: 'suppliers', field: 'supplier_id', hops: 1 } }),
    ],
  })
  const app = await mount('/resources/articles', schema, () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await addFilter(app, 'supplier_active')
  assert.deepEqual([...filterPanel(app).querySelectorAll('button')].map((button) => button.textContent), ['Yes', 'No', 'Any'], 'is, once: no empty or present')
})

test('a list filter value with an escaped comma survives the editor unchanged', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  schema.resources[0].filters = [{ name: 'ships_from', label: 'Ships from any of', help: null, input_schema: { type: 'array', items: { type: 'string' } } }]
  const app = await mount('/resources/articles?filter[ships_from]=New%20York%5C%2C%20NY,Boston', schema, () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('[data-chip=ships_from] [data-trigger]'))
  const input = filterPanel(app).querySelector('input[aria-label="Value"]')
  assert.equal(input.value, 'New York\\, NY, Boston')
  await press(app, 'Enter', input)
  const applied = new URLSearchParams(app.dom.window.location.search).get('filter[ships_from]')
  assert.equal(applied, 'New York\\, NY,Boston', 'still two values')
})

test('an integer choices filter chip shows the choice\'s title', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('priority', { type: 'integer', enum: [0, 1, 2], oneOf: [{ const: 0, title: 'Low' }, { const: 1, title: 'Normal' }, { const: 2, title: 'Urgent' }] }, { filterable: true, show_in_list: true }),
    ],
  })
  const app = await mount('/resources/articles?filter[priority][in]=1,2', schema, () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  assert.match(app.$('[data-chip=priority]')?.getAttribute('aria-label') ?? '', /Normal, Urgent/)
  assert.equal(app.$('[data-chip=priority] [data-values]').textContent, 'Normal, Urgent')
})

test('a provider list filter offers the provider\'s values and its chip shows the label', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  schema.resources[0].filters = [{ name: 'in_warehouse', label: 'Warehouse', help: null, input_schema: { type: 'string' }, options: 'dynamic' }]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/filters/in_warehouse/options')) return { body: { data: [{ value: 'north', label: 'North hub' }, { value: 'south', label: 'South hub' }] } }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await addFilter(app, 'Warehouse')
  await sleep(50)
  assert.deepEqual([...filterPanel(app).querySelectorAll('button')].map((option) => option.textContent), ['North hub', 'South hub'])
  await app.click(panelButton(app, 'South hub'))
  await sleep(50)
  assert.equal(lists(app).at(-1), '/resources/articles?filter%5Bin_warehouse%5D=south')
  assert.ok(app.$$('button').some((button) => button.textContent === 'Warehouse: South hub'), 'the chip shows the label')
})

test('an unadopted speculative 401, 403 or 404 changes nothing shared', async () => {
  const replies = {
    3: { status: 403, body: { error: { code: 'forbidden', message: 'Forbidden' } } },
    4: { status: 404, body: { error: { code: 'not_found', message: 'Not found' } } },
    5: { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out' } } },
  }
  const app = await m28bLinked((method, path) => {
    const id = /^\/resources\/cities\/records\/(\d+)/.exec(path)?.[1]
    return id ? replies[id] : null
  }, { before: fine, rows: [3, 4, 5] })
  const rows = () => app.calls.filter((call) => isRows(call.path)).length
  const listed = rows()
  for (const id of [3, 4, 5]) await hover(app, cityLink(app, id))
  await sleep(100)
  assert.deepEqual([cityReads(app, 3), cityReads(app, 4), cityReads(app, 5)], [1, 1, 1])
  assert.equal(rows(), listed, 'no denial: nothing reads again')
  const cache = app.dom.window.__backroomCache
  assert.deepEqual(cache.errorStatuses(), [], 'nothing records the failures')
  assert.equal(cache.isRevoked('record:cities:4'), false, 'a 404 revokes nothing')
  assert.ok(cityLink(app, 3) && cityLink(app, 5), 'still signed in, the list still shown')
})

test('every menu puts its state on the trigger button, and names the menu only while open', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const account = app.$$('aside button[aria-haspopup=menu]').find((button) => button.textContent.includes('user:1'))
  const row = app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]')
  for (const trigger of [account, row]) {
    assert.ok(trigger, 'the trigger is the button itself')
    assert.equal(trigger.getAttribute('aria-haspopup'), 'menu')
    assert.equal(trigger.getAttribute('aria-expanded'), 'false')
    assert.equal(trigger.getAttribute('aria-controls'), null, 'no menu to name yet')
    assert.ok(trigger.parentElement.getAttribute('aria-haspopup') === null, 'not on a wrapper')
    await app.click(trigger)
    const menu = app.$('[role=menu]')
    assert.equal(trigger.getAttribute('aria-expanded'), 'true')
    assert.ok(menu.id, 'the menu has an id')
    assert.equal(trigger.getAttribute('aria-controls'), menu.id)
    assert.ok([...menu.querySelectorAll('[role=menuitem]')].every((item) => item.getAttribute('tabindex') === '-1'), 'items are reached by the arrows')
    m31Key(app, app.dom.window.document.activeElement, 'Escape')
    await sleep(30)
    assert.ok(app.$('[role=menu]') === null)
    assert.equal(trigger.getAttribute('aria-controls'), null, 'gone with the menu')
  }
})

test('the top bar links single entries, puts groups in menus, and marks where you are', async () => {
  const app = await mount('/resources/orders', m31Manifest(), m31Api())
  assert.ok(app.$('aside:not(.relative)') === null, 'no desktop sidebar')
  const bar = m31Bar(app)
  const parts = [...bar.children].map((part) => (part.matches('a') ? `link:${part.textContent.trim()}` : `menu:${part.querySelector('button').childNodes[0].textContent}`))
  assert.deepEqual(parts, ['link:Dashboard', 'link:Approvals', 'menu:Shop', 'link:Articles', 'menu:Ops', 'link:Docs', 'menu:Governance'])
  // A group of one is a link with that entry's label; a nav link keeps its new tab and hint.
  const docs = [...bar.querySelectorAll('a')].find((anchor) => anchor.textContent.includes('Docs'))
  assert.deepEqual([docs.getAttribute('href'), docs.getAttribute('target'), docs.getAttribute('rel')], ['https://docs.example.com', '_blank', 'noopener noreferrer'])
  assert.ok(docs.querySelector('[aria-label="Opens in a new tab"]'), 'the hint')
  const articles = [...bar.querySelectorAll('a')].find((anchor) => anchor.textContent === 'Articles')
  assert.equal(articles.getAttribute('aria-current'), null)

  // The group holding the current page is marked; its item is the current page; a nav link never is.
  const shop = m31Trigger(app, 'Shop')
  assert.equal(shop.getAttribute('data-active'), 'true')
  assert.equal(m31Trigger(app, 'Ops').getAttribute('data-active'), null)
  await app.click(shop)
  const menu = app.$('[role=menu]')
  assert.equal(menu.getAttribute('aria-label'), 'Shop')
  const items = [...menu.querySelectorAll('[role=menuitem]')]
  assert.deepEqual(items.map((item) => item.childNodes[1].textContent), ['Orders', 'Refunds', 'Storefront', 'All orders', 'Sales'], 'in sidebar order')
  assert.deepEqual(items.map((item) => item.getAttribute('aria-current')), ['page', null, null, null, null])
  const storefront = items[2]
  assert.deepEqual([storefront.tagName, storefront.getAttribute('href'), storefront.getAttribute('target'), storefront.getAttribute('rel')], ['A', 'https://shop.example.com', '_blank', 'noopener noreferrer'])
  assert.ok(storefront.querySelector('[aria-label="Opens in a new tab"]'), 'the hint in a menu too')
  assert.equal(items[3].getAttribute('target'), null, 'an in-app link stays in the tab')
  assert.equal(items[3].getAttribute('href'), '/admin/resources/orders')
  // Each item shows its own badge.
  assert.deepEqual(items.map((item) => item.querySelector('[data-tone]')?.textContent ?? null), ['3', '1', null, null, null])
  assert.equal(items[1].querySelector('[data-tone]').getAttribute('data-tone'), 'critical')
  // A page in a menu is a router link: choosing it navigates in place.
  await app.click(items[4])
  assert.equal(app.dom.window.location.pathname, '/admin/pages/sales')
  assert.ok(app.$('[role=menu]') === null, 'the menu closed')
})

test('banner and header stick together in both layouts, and the list header follows their height', async () => {
  for (const navigation of ['top_bar', undefined]) {
    const schema = m31Manifest({ navigation })
    schema.actor = { ...schema.actor, id: 'user:3', display_name: 'Mia Moreau', impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: true, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } }
    const app = await mount('/resources/orders', schema, m31Api())
    const stack = app.$('[data-shell-top]')
    assert.ok(stack.className.split(' ').includes('sticky') && stack.className.split(' ').includes('top-0'), stack.className)
    assert.ok(stack.querySelector('[data-impersonation]') && stack.querySelector('header'), `${navigation}: banner and header inside`)
    assert.ok(!stack.querySelector('[data-impersonation]').className.includes('sticky'), 'the banner no longer sticks by itself')
    assert.ok(!stack.querySelector('header').className.includes('sticky'), 'nor the header')
    assert.equal(app.$$('.top-9').length, 0, 'no fixed offset')
    assert.equal(app.dom.window.document.documentElement.style.getPropertyValue('--shell-top'), '200px', 'the measured height')
    const th = app.$('thead th')
    assert.ok(th.className.includes('lg:top-[var(--shell-top,3.5rem)]'), th.className)
    assert.ok(!th.className.includes('5.75rem'), 'no impersonating branch')
    app.dom.window.__backroomUnmount()
    assert.equal(app.dom.window.document.documentElement.style.getPropertyValue('--shell-top'), '', `${navigation}: removed on unmount`)
  }
})

test('a menu holds only items and separators', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const roles = [...app.$('[role=menu]').children].map((child) => child.getAttribute('role'))
  assert.ok(roles.includes('separator') && roles.every((role) => role === 'menuitem' || role === 'separator'), roles.join('|'))
  assert.ok(app.$('[role=menu]').getAttribute('aria-describedby') === null, 'no header, nothing to describe it')
})

test('Escape leaves focus alone when it was outside the menu', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const search = app.$('header button[data-backroom-target="search"]')
  search.focus()
  m31Key(app, search, 'Escape')
  await sleep(30)
  assert.ok(app.$('[role=menu]') === null, 'closed')
  assert.ok(app.dom.window.document.activeElement === search, 'focus stayed where it was')
})

test('a list\'s shortcuts ignore keys sent to the document', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const errors = []
  app.dom.window.addEventListener('error', (event) => errors.push(event.message))
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true }))
  await sleep(30)
  assert.deepEqual(errors, [], 'no listener threw')
  assert.ok(app.dom.window.document.activeElement?.matches?.('main input[placeholder]'), 'and "/" still focuses the search box')
})

test('the Columns menu is a dialog of checkboxes; Escape closes it; one label twice is told apart', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false, show_in_list: false }),
    field('title', { type: 'string' }, { show_in_list: true }),
    field('product_id', { type: 'integer', title: 'Product' }, { list_optional: true }),
    field('product_name', { type: 'string', title: 'Product' }, { show_in_list: true }),
  ]
  const app = await mount('/resources/articles', m12Manifest({}, fields), () => page([{ id: 1, title: 'Hello', product_name: 'Mug' }]))
  const document = app.dom.window.document
  const button = app.button('Columns')
  assert.equal(button.getAttribute('aria-haspopup'), 'dialog')
  button.focus()
  await app.click(button)
  const menu = app.$('[data-columns-menu]')
  assert.equal(menu.getAttribute('role'), 'dialog')
  assert.equal(button.getAttribute('aria-controls'), menu.id)
  const group = menu.querySelector('[role=group]')
  assert.ok(group, 'the checkboxes are a group')
  assert.ok(menu.querySelector('[role=menuitemcheckbox], [role=menu]') === null, 'no menu roles around checkboxes')
  const names = [...group.querySelectorAll('input[type=checkbox]')].map((box) => box.getAttribute('aria-label'))
  assert.deepEqual(names, ['title', 'Product (product_id)', 'Product (product_name)'])
  assert.ok(group.contains(document.activeElement), 'focus moves to the first checkbox it can change')
  document.activeElement.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  await sleep(100)
  assert.ok(app.$('[data-columns-menu]') === null)
  assert.ok(document.activeElement === button, 'focus returns to the button')
})

test('a 401 forgets the stored schema', async () => {
  const schema = () => ({ __reply: { body: m12Manifest(), headers: { ETag: '"s1"' } } })
  const app = await mount('/resources/articles', schema, (method, path) => (isRows(path) ? { status: 401, body: { error: { code: 'unauthenticated', message: 'Out.' } }, delay: 600 } : incidental(method, path)))
  const storage = app.dom.window.sessionStorage
  const stored = () => Object.keys(storage).filter((key) => key.endsWith('schema'))
  assert.equal(stored().length, 1, 'the schema is kept for the session')
  await sleep(700)
  assert.match(app.$('#root').textContent, /session/i, 'signed out')
  assert.deepEqual(stored(), [], 'and nothing read under it stays behind')
})

test('craft: a KPI cell scales its figure and wraps its title when narrow instead of cutting them', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('kpi', 'value')])
  const app = await mount('/', schema, () => ({ body: { data: widgetItem('kpi', valueCard(4158)) } }))
  const frame = app.$('[data-slot="kpi"] [data-shape="value"]')
  assert.match(frame.className, /@container/, 'the cell is a size container')
  assert.match(app.$('[data-slot="kpi"] [data-kpi]').className, /@max-\[15rem\]:text-\[min\(1\.5rem,13\.5cqi\)\]/)
  assert.match(frame.querySelector('p').className, /(^| )line-clamp-2( |$)/, 'its title takes a second line before it is cut')
  assert.match(frame.querySelector('p').className, /text-\[13px\]\/4/, 'at the one card-title size, narrow or wide')
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /@container not \(width>=15rem\)|@container \(width<15rem\)/, 'the narrow rules are built')
})

test('craft: the Columns panel measures its room: upward near the bottom, its list scrolling, Reset in view', async () => {
  const app = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello', notes: 'n' }]), { before: atRect(LOW) })
  await app.click(app.button('Columns'))
  const panel = app.$('[data-columns-menu]')
  assert.equal(panel.dataset.side, 'above')
  assert.equal(panel.style.maxHeight, '588px')
  assert.match(panel.querySelector('[role=group]').className, /overflow-y-auto/)
  assert.match(panel.lastElementChild.className, /shrink-0/, 'Reset never scrolls away')
})

test('craft: Search is in the header on every width, with the shortcut this platform uses', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const search = app.$('[data-search]')
  assert.doesNotMatch(search.className, /(^| )hidden( |$)/, 'shown on phones too')
  assert.match(search.querySelector('span').className, /max-sm:sr-only/, 'an icon button on phones, still named "Search…"')
  assert.equal(search.textContent.replace(search.querySelector('kbd').textContent, ''), 'Search…')
  assert.equal(search.querySelector('kbd').textContent, 'Ctrl K', 'not the Mac glyph off a Mac')
  const mac = await mount('/', m10Manifest(), () => ({ body: { data: [] } }), { before: (window) => Object.defineProperty(window.navigator, 'platform', { configurable: true, get: () => 'MacIntel' }) })
  assert.equal(mac.$('[data-search] kbd').textContent, '⌘K')
})

// ── Round 3 craft: card titles, scroll edges, fitted columns, phone cards, palette matches ──

test('craft: every card kind titles itself in one type style, so titles in a row line up', async () => {
  const items = [widgetSlot('kpi', 'value'), widgetSlot('kv', 'key_value', { span: 1, rows: 2 }), widgetSlot('rows', 'table')]
  const data = {
    kpi: valueCard(41),
    kv: { kind: 'key_value', entries: [entry('Import window', '02:00–04:00 UTC'), entry('On call', 'ops')] },
    rows: tableData([{ key: 'order', label: 'Order', cell: { type: 'text' } }], [['A-1']]),
  }
  const app = await mount('/', withDashboard(m10Manifest(), items), (method, path) => {
    const id = path.split('?')[0].split('/').at(-1)
    return data[id] ? { body: { data: widgetItem(id, data[id]) } } : incidental(method, path)
  })
  const titles = ['kpi', 'kv', 'rows'].map((id) => app.$(`[data-slot="${id}"] p[title="${id}"]`))
  assert.ok(titles.every(Boolean), 'each card has its title')
  for (const title of titles) {
    assert.match(title.className, /text-\[13px\]\/4 font-medium text-muted-foreground/)
    assert.match(title.className, /line-clamp-2/, 'a long title wraps before it is cut')
  }
  // A key-value row keeps a time whole: the label gives way (on two lines) before the value.
  const value = app.$$('[data-slot="kv"] dd').find((dd) => dd.textContent === '02:00–04:00 UTC')
  assert.ok(value, 'the time is shown')
  assert.match(value.className, /shrink-0/)
  assert.match(value.previousElementSibling.querySelector('span:last-child').className, /line-clamp-2/)
})

test('craft: a list wider than its card shades the edge with more past it', async () => {
  const app = await mount('/resources/articles', m12Manifest(), () => page([{ id: 1, title: 'Hello', status: 'draft' }]))
  const scroller = app.$('table').parentElement
  const set = (left) => {
    for (const [name, value] of Object.entries({ scrollWidth: 1000, clientWidth: 400, scrollLeft: left })) Object.defineProperty(scroller, name, { configurable: true, get: () => value })
    scroller.dispatchEvent(new app.dom.window.Event('scroll'))
  }
  assert.ok(app.$('[data-scroll-edge]') === null, 'no shade on a list that fits')
  set(0)
  await sleep(20)
  assert.ok(app.$('[data-scroll-edge="end"]'), 'more to the right')
  assert.ok(app.$('[data-scroll-edge="start"]') === null)
  set(600)
  await sleep(20)
  assert.ok(app.$('[data-scroll-edge="start"]'), 'more to the left')
  assert.ok(app.$('[data-scroll-edge="end"]') === null, 'nothing past the end')
  assert.equal(app.$('[data-scroll-edge="start"]').getAttribute('aria-hidden'), 'true')
})

test('craft: a phone\'s row card shows the three most important fields, the money among them', async () => {
  const app = await mount('/resources/articles', m12Manifest({}, roundThreeFields()), () => page([roundThreeRow]))
  const cell = (name) => app.$(`tbody td[data-label="${name}"]`)
  for (const name of ['status', 'quantity', 'total']) assert.match(cell(name).className, /max-sm:block/, `${name} is on the card`)
  for (const name of ['domain', 'product']) assert.match(cell(name).className, /max-sm:hidden/, `${name} steps aside`)
})

test('craft: on a phone a table card sets aside its least important columns, so the money and the outcome stay in sight', async () => {
  const orders = {
    kind: 'table',
    columns: [
      { key: 'order', label: 'Order', cell: { type: 'record', resource: 'articles' } },
      { key: 'status', label: 'Status', cell: { type: 'badge', tones: [['Paid', 'positive']] } },
      { key: 'placed', label: 'Placed', cell: { type: 'date' } },
      { key: 'total', label: 'Total', cell: { type: 'number', format: { type: 'currency', code: 'EUR', minor_units: true } } },
    ],
    rows: [[1, 'Paid', '2026-12-01', 1450]],
    totals: [null, null, null, 1450],
    empty_text: null,
  }
  const audit = {
    kind: 'table',
    columns: [
      { key: 'when', label: 'When', cell: { type: 'instant' } },
      { key: 'actor', label: 'Actor', cell: { type: 'actor' } },
      { key: 'event', label: 'Event', cell: { type: 'text' } },
      { key: 'outcome', label: 'Outcome', cell: { type: 'badge', tones: [['ok', 'positive']] } },
    ],
    rows: [['2026-12-09T17:44:00Z', { kind: 'human', id: 'moderator-agent' }, 'resource.updated', 'ok']],
    empty_text: null,
  }
  // A 375 px phone: each card's body is 343 px; each column's natural width as a browser lays it out.
  const natural = { Order: 90, Status: 100, Placed: 120, Total: 90, When: 170, Actor: 150, Event: 140, Outcome: 90 }
  const phone = (desktop) => (window) => {
    window.matchMedia = (query) => ({ matches: desktop && query === '(min-width: 64rem)', addEventListener() {}, removeEventListener() {} })
    Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get() { return this.classList?.contains('card-scroll') ? 343 : 0 } })
    Object.defineProperty(window.HTMLElement.prototype, 'offsetWidth', { configurable: true, get() { return this.tagName === 'TH' ? natural[this.textContent.trim()] ?? 0 : 0 } })
  }
  const schema = withDashboard(m10Manifest(), [widgetSlot('recent', 'table'), widgetSlot('audit', 'table')])
  const api = shellFirst((_, path) => ({ body: { data: path.includes('audit') ? widgetItem('audit', audit) : widgetItem('recent', orders) } }))
  const app = await mount('/', schema, api, { before: phone(false) })
  const heads = (slot) => app.$$(`[data-slot="${slot}"] thead th`).map((th) => th.textContent.trim())
  assert.deepEqual(heads('recent'), ['Order', 'Status', 'Total'], 'the date steps aside for the money')
  assert.equal(app.$$('[data-slot="recent"] tbody tr')[0].cells.length, 3, 'from every row')
  assert.match(app.$('[data-slot="recent"] tfoot').textContent, /Total.*14\.50/, 'the totals row keeps its label and figure')
  assert.deepEqual(heads('audit'), ['Event', 'Outcome'], 'the time and then the actor step aside for what happened')
  const cell = app.$('[data-slot="recent"] tbody td')
  for (const name of ['max-sm:px-2.5', 'max-sm:first:pl-4', 'max-sm:last:pr-4']) assert.ok(cell.className.split(' ').includes(name), `tighter gaps on a phone, the card's edge kept: ${cell.className}`)
  // A wider screen keeps every column, scrolling sideways if it must.
  const wide = await mount('/', schema, api, { before: phone(true) })
  assert.deepEqual(wide.$$('[data-slot="audit"] thead th').map((th) => th.textContent.trim()), ['When', 'Actor', 'Event', 'Outcome'])
})

// --- Craft polish: fixed pager slots, column budgets, board holes, chart tips, table links ------

test('a list\'s sticky header row is opaque, so rows scrolling under it never print through its labels', async () => {
  const app = await mount('/resources/articles', m10Manifest(), m31Api())
  const heads = app.$$('main table thead th')
  assert.ok(heads.length > 2, 'a header row')
  for (const head of heads) {
    const classes = head.className.split(' ')
    assert.ok(classes.includes('bg-table-head'), head.className)
    assert.ok(!classes.some((name) => /^(\w+:)*bg-[\w-]+\/\d+$/.test(name)), `no translucent background: ${head.className}`)
  }
  // The token is a blend of two opaque theme colours, never a colour with alpha.
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  const rules = [...css.matchAll(/\.bg-table-head\{background-color:([^}]*)\}/g)].map((rule) => rule[1])
  assert.ok(rules.length > 0, 'the utility is built')
  assert.ok(rules.some((value) => /^color-mix\(in oklab, var\(--muted\) 60%, var\(--surface\)\)$/.test(value)), rules.join(' | '))
  assert.ok(rules.every((value) => /^(var\(--muted\)|color-mix\(in oklab, var\(--muted\) 60%, var\(--surface\)\))$/.test(value)), `only opaque colours: ${rules.join(' | ')}`)
})

test('craft: one line of tags shows whole chips and "+N", never a cut chip beside more', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('tags', { type: 'array', items: { type: 'integer' } }, { show_in_list: true, kind: 'many', relation_kind: 'many', many: { mode: 'field', max_items: 50, pivot: [], target: 'tags', detach_needs_approval_for_bots: false } }),
    ],
  })
  const app = await mount('/resources/articles', schema, () => listPage([{ id: 1, tags: [1, 2, 3] }]), {
    before: (window) => {
      // A 100 px cell and 40 px chips: one chip and "+2" fit, two chips and "+1" don't.
      const width = (own) => Object.defineProperty(window.HTMLElement.prototype, own, { configurable: true, get() { return this.hasAttribute?.('data-chips') ? 100 : this.hasAttribute?.('data-chip') ? 40 : 0 } })
      width('clientWidth')
      width('offsetWidth')
    },
  })
  const line = app.$('tbody [data-chips]')
  const chips = [...line.querySelectorAll('[data-chip]')]
  const shown = chips.filter((chip) => !/\binvisible\b/.test(chip.className))
  assert.equal(shown.length, 1, 'only what fits whole')
  assert.ok(chips.filter((chip) => /\binvisible\b/.test(chip.className)).every((chip) => chip.getAttribute('aria-hidden') === 'true'), 'the rest is out of sight and out of the accessible text')
  assert.match(line.textContent, /\+2$/)
})

test('craft: a table card links to its whole list from its header, and a sideways table fades at its edge', async () => {
  const table = tableData([{ key: 'order', label: 'Order', cell: { type: 'text' } }], [['A-1']], { more: { label: 'View all orders', href: '/admin/resources/articles' } })
  const schema = withDashboard(m10Manifest(), [widgetSlot('recent', 'table')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('recent', table) } })))
  const more = app.$('[data-slot="recent"] [data-more] a')
  assert.ok(more, 'a link in the header')
  assert.match(more.textContent, /View all orders/)
  assert.equal(more.getAttribute('href'), '/admin/resources/articles', 'in the app')
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.card-scroll\[data-fade-end\]\{[^}]*mask-composite:intersect/)
})

test('DX polish: nav_order sorts the entries inside each group, keeping their order on ties', async () => {
  for (const navigation of ['sidebar', 'top_bar']) {
    const schema = m31Manifest({ navigation })
    const byKey = (key) => schema.nav.find((link) => link.key === key)
    schema.resources.find((resource) => resource.slug === 'refunds').nav_order = -5
    byKey('2').nav_order = -5
    byKey('0').nav_order = 3
    schema.pages[0].nav_order = -10
    // Weights never move an entry to another group.
    schema.resources.find((resource) => resource.slug === 'jobs').nav_order = -1
    const app = await mount('/', schema, m31Api())
    const model = app.dom.window.__backroomNav()
    assert.deepEqual(model.groups.map((group) => group.key), ['nav:group:shop', 'nav:group:resources', 'nav:group:ops', 'nav:group:help'], `${navigation}: the groups stay put`)
    assert.deepEqual(model.groups[0].entries.map((entry) => entry.key), [
      'nav:page:sales', 'nav:resource:refunds', 'nav:link:2', 'nav:resource:orders', 'nav:link:0',
    ], `${navigation}: ascending weights; a resource before a link of the same weight`)
    assert.deepEqual(model.groups[2].entries.map((entry) => entry.key), ['nav:resource:jobs', 'nav:resource:tasks'], `${navigation}: negative first`)
  }
  // The sidebar draws the model's order.
  const schema = m31Manifest({ navigation: 'sidebar' })
  schema.pages[0].nav_order = -1
  const app = await mount('/', schema, m31Api())
  const labels = app.$$('aside nav a').map((anchor) => anchor.textContent.replace(/\d+$/, '').trim())
  assert.ok(labels.indexOf('Sales') >= 0 && labels.indexOf('Sales') < labels.indexOf('Orders'), labels.join('|'))
  // Without weights, the order is as before: resources, then links, then pages.
  const plain = await mount('/', m31Manifest({ navigation: 'sidebar' }), m31Api())
  assert.deepEqual(plain.dom.window.__backroomNav().groups[0].entries.map((entry) => entry.key), [
    'nav:resource:orders', 'nav:resource:refunds', 'nav:link:0', 'nav:link:2', 'nav:page:sales',
  ])
})

test('a boolean\'s labels and badge show words, and a plain boolean keeps its icons', async () => {
  const app = await mount('/resources/articles', manifest({ fields: dx2Fields() }), () => listPage(dx2Rows()))
  const cells = (index) => app.$$('tbody tr')[index].querySelectorAll('td')
  const [first, second] = [cells(0), cells(1)]
  // Columns (no bulk action, so no checkboxes): id, visible, active, stocked, plain, owner, customer_name, note, actions.
  assert.equal(first[1].textContent, 'Visible')
  assert.equal(second[1].textContent, 'Hidden')
  assert.ok(first[1].querySelector('svg') === null, 'labels replace the icon')
  const badge = (cell) => cell.querySelector('span')
  assert.equal(first[2].textContent, 'Yes', 'a badge without labels says Yes / No')
  assert.match(badge(first[2]).className, /text-positive/)
  assert.equal(second[2].textContent, 'No')
  assert.match(badge(second[2]).className, /text-muted-foreground/, 'neutral')
  assert.equal(first[3].textContent, 'In stock', 'labels inside the badge')
  assert.match(badge(first[3]).className, /text-positive/)
  assert.equal(second[3].textContent, 'Sold out')
  assert.match(badge(second[3]).className, /text-critical/)
  assert.equal(first[4].querySelector('svg')?.getAttribute('aria-label'), 'Yes', 'the check mark, unchanged')
  assert.equal(second[4].querySelector('svg')?.getAttribute('aria-label'), 'No', 'the dash icon, unchanged')
  assert.equal(second[4].textContent, '')
  // A labelled boolean's column is as wide as a badge's, a plain one stays narrow.
  const cols = app.$$('colgroup col').map((col) => col.style.width)
  const rem = (index) => parseFloat(cols[index])
  assert.ok(rem(1) > rem(4), `${cols[1]} vs ${cols[4]}`)
  assert.ok(Math.abs(rem(1) - rem(2)) < 1e-4, `${cols[1]} vs ${cols[2]}`)
})

test('the empty label goes through the language catalog', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Unassigned: 'Не назначен' } }
  const app = await mount('/resources/articles', manifest({ fields: dx2Fields() }), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return path.split('?')[0] === '/resources/articles' ? listPage(dx2Rows()) : incidental(method, path)
  }, { bootstrap: ruBootstrap })
  assert.equal(app.$$('tbody tr')[1].querySelectorAll('td')[5].textContent, 'Не назначен')
})

test('a boolean filter uses the field\'s labels in its chip and its choices', async () => {
  const app = await mount('/resources/articles?filter[visible][eq]=false', manifest({ fields: dx2Fields() }), () => listPage([]))
  const chip = app.$('[data-chip=visible]')?.getAttribute('aria-label') ?? ''
  assert.match(chip, /Hidden/)
  assert.doesNotMatch(chip, /\bno\b/)
  await app.click(app.$('[data-chip=visible] [data-trigger]'))
  const options = [...(filterPanel(app)?.querySelectorAll('button') ?? [])].map((button) => button.textContent.trim())
  assert.ok(options.includes('Visible') && options.includes('Hidden'), options.join('|'))
})

test('the row menu column is pinned to the right edge with an opaque background when the table scrolls sideways', async () => {
  const overflowing = (window) => {
    Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get() { return this.classList?.contains('overflow-x-auto') ? 600 : 0 } })
    Object.defineProperty(window.HTMLElement.prototype, 'offsetWidth', { configurable: true, get() { return this.tagName === 'TABLE' ? 900 : 0 } })
  }
  const app = await mount('/resources/articles', manifest({ fields: dx2Fields() }), () => listPage(dx2Rows()), { before: overflowing })
  const head = app.$$('thead th').at(-1)
  assert.equal(head.textContent, 'Row actions')
  assert.match(head.className, /\bsticky\b/)
  assert.match(head.className, /\bright-0\b/)
  assert.match(head.className, /\bbg-table-head\b/)
  assert.match(head.className, /shadow-\[-1px_0_0_var\(--color-border\)\]/)
  assert.doesNotMatch(head.className, /bg-muted\/60/, 'opaque, so columns scrolling under it never show through')
  for (const row of app.$$('tbody tr')) {
    const cell = row.querySelector('td:last-child')
    assert.ok(cell.querySelector('button[aria-label="Open row menu"]'))
    assert.match(cell.className, /\bsticky\b/)
    assert.match(cell.className, /\bright-0\b/)
    assert.match(cell.className, /\bbg-surface\b/)
    assert.match(cell.className, /shadow-\[-1px_0_0_var\(--color-border\)\]/)
  }
  const other = app.$$('tbody tr')[0].querySelectorAll('td')[2]
  assert.doesNotMatch(other.className, /\bsticky\b/, 'only the menu column')
})

test('an open menu follows its scrolling trigger, ignores other scrolls, and focuses without scrolling', async () => {
  const app = await mount('/resources/articles', manifest({ fields: dx2Fields() }), () => listPage(dx2Rows()))
  const window = app.dom.window
  let rect = { top: 100, bottom: 130, left: 980, right: 1010, width: 30, height: 30, x: 980, y: 100 }
  window.HTMLElement.prototype.getBoundingClientRect = () => ({ ...rect, toJSON() {} })
  const focused = []
  const focus = window.HTMLElement.prototype.focus
  window.HTMLElement.prototype.focus = function (options) {
    focused.push(options)
    return focus.call(this, options)
  }
  const trigger = app.$$('tbody button[aria-label="Open row menu"]')[0]
  await app.click(trigger)
  const menu = () => app.$('[role=menu]')
  assert.ok(menu(), 'open')
  assert.equal(trigger.getAttribute('aria-expanded'), 'true')
  assert.ok(focused.length > 0 && focused.every((options) => options?.preventScroll === true), JSON.stringify(focused))
  assert.equal(menu().style.right, `${window.innerWidth - 1010}px`)

  // The table's box scrolls: the menu moves with the trigger.
  const box = trigger.closest('table').parentElement
  rect = { ...rect, left: 880, right: 910, x: 880 }
  box.dispatchEvent(new window.Event('scroll'))
  await sleep(30)
  assert.ok(menu(), 'still open')
  assert.equal(menu().style.right, `${window.innerWidth - 910}px`, 'moved with the trigger')
  // The page scrolls too.
  rect = { ...rect, top: 60, bottom: 90, y: 60 }
  window.document.dispatchEvent(new window.Event('scroll'))
  await sleep(30)
  assert.equal(menu().style.top, '94px')

  // A scroll in an unrelated box, or inside the menu, changes nothing, even with the trigger reported away.
  const elsewhere = window.document.createElement('div')
  window.document.body.append(elsewhere)
  rect = { ...rect, left: -200, right: -170, x: -200 }
  elsewhere.dispatchEvent(new window.Event('scroll'))
  menu().dispatchEvent(new window.Event('scroll'))
  await sleep(30)
  assert.ok(menu(), 'an unrelated scroll leaves it open')

  // Scrolled off screen: closed.
  box.dispatchEvent(new window.Event('scroll'))
  await sleep(30)
  assert.ok(menu() === null, 'closed once the trigger is gone')
  assert.equal(trigger.getAttribute('aria-expanded'), 'false')

  // Escape hands focus back to the trigger without scrolling.
  rect = { ...rect, left: 980, right: 1010, x: 980 }
  await app.click(trigger)
  focused.length = 0
  menu().dispatchEvent(new window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.ok(menu() === null)
  assert.ok(window.document.activeElement === trigger)
  assert.ok(focused.some((options) => options?.preventScroll === true), JSON.stringify(focused))
})

// --- List cursors: a `paging: "cursor"` list reads each next page by the cursor its shown reply handed out ---

/**
 * A scripted list of `n` rows that pages by number or by cursor (`c-<page>-<per_page>-<sort>`).
 * `cursors(page)` says whether page `page`'s reply hands one out; `reply(path)` may answer first.
 */
const cursorApi = (n, { cursors = () => true, reply = () => null } = {}) =>
  withCount((method, path) => {
    if (!isRows(path)) return incidental(method, path)
    const scripted = reply(path)
    if (scripted) return scripted
    const params = new URLSearchParams(path.split('?')[1] ?? '')
    const perPage = Number(params.get('per_page') ?? 25)
    const cursor = params.get('cursor')
    const at = cursor ? Number(cursor.split('-')[1]) : Number(params.get('page') ?? 1)
    const rows = Array.from({ length: n }, (_, index) => ({ id: index + 1, title: `Row ${index + 1}` })).slice((at - 1) * perPage, at * perPage)
    const more = at * perPage < n
    const body = listBody(rows, { page: at, per_page: perPage, total: null, has_more: more })
    if (more && cursors(at)) body.next_cursor = `c-${at + 1}-${perPage}-${params.get('sort') ?? ''}`
    return { body }
  }, n)
const cursorSchema = () => m8Manifest({ paging: 'cursor' })
const rowReads = (app) => app.calls.filter((call) => call.method === 'GET' && isRows(call.path)).map((call) => new URLSearchParams(call.path.split('?')[1] ?? ''))
const nextPage = (app) => app.click(app.$('button[aria-label="Next page"]'))
const goTo = async (app, path) => {
  app.dom.window.__backroomPaths.navigate(path)
  await sleep(250)
}
const refusal = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { cursor: ['This list position no longer applies; start again from the first page.'] } } } }

test('cursor paging: Next reads by cursor and the address keeps the page; Back and Forward reuse it', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60))
  await nextPage(app)
  const second = rowReads(app).at(-1)
  assert.equal(second.get('cursor'), 'c-2-25-')
  assert.equal(second.get('page'), null)
  assert.match(app.dom.window.location.search, /page=2/)
  assert.match(app.$('main tbody').textContent, /Row 26/)
  await app.click(app.$('button[aria-label="Previous page"]'))
  assert.ok(rowReads(app).every((params) => params.get('page') === null), 'page 1 needs no page and no cursor')
  app.dom.window.history.back()
  await sleep(250)
  assert.match(app.dom.window.location.search, /page=2/)
  assert.ok(rowReads(app).filter((params) => params.has('cursor') || params.has('page')).every((params) => params.get('cursor') === 'c-2-25-'), 'page 2 is only ever read by its cursor')
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-3-25-')
})

test('cursor paging: a refresh whose cursor is refused isn\'t over until the page read by its number lands', async () => {
  let wrote = false
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60, { reply: (path) => {
    if (!wrote) return null
    if (path.includes('cursor=')) return refusal
    return { body: listBody([{ id: 99, title: 'Read by number' }], { page: 2, total: null }), delay: 400 }
  } }))
  await nextPage(app)
  wrote = true
  const cache = app.dom.window.__backroomCache
  cache.afterWrite('articles')
  let over = false
  const done = cache.refreshed('articles', []).then(() => { over = true })
  await sleep(200)
  assert.equal(over, false)
  await done
  assert.match(app.$('tbody').textContent, /Read by number/)
})

test('cursor paging: a new query starts afresh, and a cursor never serves another page size', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(200))
  await nextPage(app)
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-3-25-')
  // A new sort starts on page 1, and its own reply's cursor reads its page 2.
  await app.click(app.$('button[aria-label="Sort by title"]'))
  assert.equal(rowReads(app).at(-1).get('cursor'), null)
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-2-25-title')
  // Straight to page 3 under 50 rows a page: no reply at that size handed a cursor, so by number.
  await goTo(app, '/resources/articles?page=3&per_page=50')
  const deep = rowReads(app).at(-1)
  assert.equal(deep.get('cursor'), null)
  assert.equal(deep.get('page'), '3')
  assert.equal(deep.get('per_page'), '50')
  // Then on from that reply's cursor.
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-4-50-')
})

test('cursor paging: a navigation to a page with a cursor reads it once, the preload and the page together', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60))
  await nextPage(app)
  await app.click(app.$('button[aria-label="Previous page"]'))
  // Page 2 is cached: leave it uncached under the same identity, then navigate to it.
  cacheApi(app).afterWrite('articles')
  await sleep(250)
  const before = rowReads(app).length
  await goTo(app, '/resources/articles?page=2')
  const reads = rowReads(app).slice(before).filter((params) => params.get('cursor') || params.get('page'))
  assert.equal(reads.length, 1, reads.map(String).join(' | '))
  assert.equal(reads[0].get('cursor'), 'c-2-25-')
})

test('cursor paging: a reload or a deep link reads by number, then pages on by cursor', async () => {
  const app = await mount('/resources/articles?page=4', cursorSchema(), cursorApi(200))
  assert.equal(rowReads(app).at(-1).get('page'), '4')
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-5-25-')
})

test('cursor paging: a delayed reply to an earlier query records nothing', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(200, {
    reply: (path) => (path.includes('cursor=c-2-25-') && !path.includes('sort=') ? { body: listBody([{ id: 26, title: 'Row 26' }], { page: 2, per_page: 25, total: null, has_more: true, next_cursor: 'c-3-25-' }), delay: 500 } : null),
  }))
  app.$('button[aria-label="Next page"]').click()
  await sleep(60)
  await app.click(app.$('button[aria-label="Sort by title"]'))
  await sleep(600)
  // Page 3 of the first query: its page 2 was never shown, so its cursor was never recorded.
  await goTo(app, '/resources/articles?page=3')
  const third = rowReads(app).at(-1)
  assert.equal(third.get('cursor'), null)
  assert.equal(third.get('page'), '3')
})

test('cursor paging: a session change forgets every cursor before anything reads again', async () => {
  let fresh = false
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(200, { cursors: (at) => !(fresh && at === 2) }))
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-2-25-')
  const before = rowReads(app).length
  fresh = true
  cacheApi(app).setSession('another-session')
  await sleep(300)
  const after = rowReads(app).slice(before)
  assert.ok(after.length >= 1, 'page 2 reads again')
  assert.ok(after.every((params) => params.get('cursor') === null), after.map(String).join(' | '))
  assert.equal(after[0].get('page'), '2')
  // The new session's page 2 handed out no cursor: page 3 by number.
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('page'), '3')
  assert.equal(rowReads(app).at(-1).get('cursor'), null)
})

test('cursor paging: a refreshed page that loses its cursor drops the ones after it', async () => {
  let lost = false
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(200, { cursors: (at) => !(lost && at === 2) }))
  await nextPage(app)
  await nextPage(app)
  await app.click(app.$('button[aria-label="Previous page"]'))
  assert.match(app.dom.window.location.search, /page=2/)
  lost = true
  cacheApi(app).afterWrite('articles')
  await sleep(300)
  await nextPage(app)
  const third = rowReads(app).at(-1)
  assert.equal(third.get('cursor'), null)
  assert.equal(third.get('page'), '3')
})

test('cursor paging: a refused cursor reads the same page by number once, showing no error', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60, { reply: (path) => (path.includes('cursor=c-2-') ? refusal : null) }))
  await nextPage(app)
  await sleep(200)
  const reads = rowReads(app).filter((params) => params.get('cursor') || params.get('page'))
  assert.deepEqual(reads.map((params) => [params.get('cursor'), params.get('page')]), [['c-2-25-', null], [null, '2']])
  assert.match(app.$('main tbody').textContent, /Row 26/)
  assert.ok(!app.$('main').textContent.includes('no longer applies'), 'the refusal is never shown')
  // Any other error shows as before.
  const failing = await mount('/resources/articles', cursorSchema(), cursorApi(60, { reply: (path) => (path.includes('cursor=c-2-') ? { status: 500, body: { error: { code: 'server_error', message: 'Broken.' } } } : null) }))
  await nextPage(failing)
  await sleep(200)
  assert.match(failing.$('main').textContent, /Broken\./)
})

test('cursor paging: a late refusal from before the page was read again changes nothing', async () => {
  let first = true
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60, {
    reply: (path) => {
      if (!path.includes('cursor=c-2-') || !first) return null
      first = false
      return { ...refusal, delay: 500 }
    },
  }))
  app.$('button[aria-label="Next page"]').click()
  await sleep(100)
  // A write moves the key's epoch: the page reads its cursor again, and that reply stands.
  cacheApi(app).afterWrite('articles')
  await sleep(800)
  const reads = rowReads(app).filter((params) => params.get('cursor') || params.get('page'))
  assert.ok(reads.every((params) => params.get('page') === null), reads.map(String).join(' | '))
  assert.match(app.$('main tbody').textContent, /Row 26/)
  // The late refusal forgot nothing: page 2 again is its cursor read, never one by number.
  await goTo(app, '/resources/articles')
  await goTo(app, '/resources/articles?page=2')
  assert.ok(rowReads(app).every((params) => params.get('page') !== '2'), rowReads(app).map(String).join(' | '))
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-3-25-')
})

test('cursor paging: a refusal forgets only its own cursor', async () => {
  const app = await mount('/resources/articles', cursorSchema(), cursorApi(60, { reply: (path) => (path.includes('cursor=c-3-') ? refusal : null) }))
  await nextPage(app)
  await nextPage(app)
  await sleep(200)
  assert.equal(rowReads(app).at(-1).get('page'), '3')
  // Page 2's cursor still stands: back there, nothing reads it by number.
  await goTo(app, '/resources/articles?page=2')
  assert.ok(rowReads(app).every((params) => params.get('page') !== '2'), rowReads(app).map(String).join(' | '))
})

test('cursor paging: a denial over a page read by cursor recovers once, by number, and never loops', async () => {
  let denied = false
  const no = { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
  const api = cursorApi(60)
  const app = await mount('/resources/articles', cursorSchema(), (method, path) => (denied && path.startsWith('/resources/articles') ? no : api(method, path)))
  await nextPage(app)
  assert.equal(rowReads(app).at(-1).get('cursor'), 'c-2-25-')
  const cache = cacheApi(app)
  const counts = () => app.calls.filter((call) => call.path.startsWith('/resources/articles/count')).length
  const [generation, countsBefore, readsBefore] = [cache.currentGeneration(), counts(), rowReads(app).length]
  denied = true
  // The count asks again and is denied: it triggers the clear.
  await cache.invalidate({ kind: 'count', resource: 'articles' })
  await sleep(400)
  assert.equal(cache.currentGeneration(), generation + 1, 'one clear')
  assert.equal(counts(), countsBefore + 1, 'the count is asked once')
  const after = rowReads(app).slice(readsBefore)
  assert.equal(after.map(String).join(' | '), after.length === 1 && after[0].get('page') === '2' && !after[0].has('cursor') ? String(after[0]) : 'page 2 once, by number')
  const denials = cache.errorStatuses().filter(([, status]) => status === 403).map(([key]) => key[0])
  assert.ok(denials.includes('list') && denials.includes('count'), `both keep their denials (${denials})`)
  await sleep(300)
  assert.equal(rowReads(app).length + counts(), readsBefore + 1 + countsBefore + 1, 'bounded: nothing more')
})

test('cursor paging: a reply read by a cursor goes once nobody shows it, and with the session', async () => {
  let minted = 0
  const api = cursorApi(60)
  const app = await mount('/resources/articles', cursorSchema(), (method, path) => {
    const reply = api(method, path)
    // Every reply hands out a cursor of its own, as the server's do.
    if (reply?.body?.next_cursor) reply.body.next_cursor += `-${++minted}`
    return reply
  })
  const cache = cacheApi(app)
  const byCursor = (keys) => keys.filter((key) => key[0] === 'list' && key[2].includes('cursor=')).length
  const held = () => byCursor(cache.snapshots())
  for (let trip = 0; trip < 4; trip++) {
    await nextPage(app)
    assert.match(app.$('main tbody').textContent, /Row 26/)
    await app.click(app.$('button[aria-label="Previous page"]'))
  }
  assert.equal(new Set(rowReads(app).map((params) => params.get('cursor')).filter(Boolean)).size, 4, 'four cursors read')
  assert.equal(held(), 0, 'no page 2 is held once page 1 shows')
  assert.equal(byCursor(cache.listeners()), 0, 'no listener set is kept for a page 2 nobody shows')
  cache.setSession('another-session')
  await sleep(300)
  assert.equal(held(), 0)
  assert.equal(byCursor(cache.listeners()), 0)
  assert.ok(!cache.dump().includes('Row 26'), 'nothing of page 2 is left')
  assert.ok(cache.snapshots().every((key) => key[0] !== 'list' || !key[2].includes('cursor=')))
})

test('cursor paging: a list without the hint never sends a cursor', async () => {
  const app = await mount('/resources/articles', m8Manifest(), cursorApi(60))
  await nextPage(app)
  await nextPage(app)
  assert.ok(rowReads(app).every((params) => params.get('cursor') === null))
  assert.equal(rowReads(app).at(-1).get('page'), '3')
})

test('preset columns keep independent choices, row preloads and count summaries', async () => {
  const views = ['mine', 'recent', 'plain'].map((name) => ({ name, label: name, help: null, badge: null, count: false, ...(name === 'plain' ? {} : { list_columns: ['title', 'status'] }) }))
  const schema = m12Manifest({ views })
  schema.resources[0].fields.push(field('stock', { type: 'integer' }, { kind: 'integer', summary: 'sum', list_optional: true }))
  const base = 'backroom:main:columns:user:1:articles'
  const before = (win) => {
    win.localStorage.setItem(base, JSON.stringify({ on: ['notes'], off: [] }))
    win.localStorage.setItem(base + ':view:mine', JSON.stringify({ on: ['stock'], off: [] }))
  }
  const app = await mount('/resources/articles?view=mine', schema, (method, path) => isRows(path) ? page([{ id: 1, title: 'Post', stock: 5 }]) : incidental(method, path), { before })
  const storage = app.dom.window.localStorage
  const headers = () => app.$$('thead th').map((th) => th.textContent.trim()).filter(Boolean)
  assert.ok(headers().includes('stock'))
  assert.ok(rowsOf(app).length && rowsOf(app).every((p) => p.includes('fields=title%2Cstatus%2Cstock%2Cid')))
  const counts = app.calls.filter((c) => isCount(c.path))
  assert.ok(counts.length && counts.every((c) => c.path.includes('with=summaries')))
  const select = (name) => app.click(app.$(`button[data-view="${name}"]`))
  await select('recent')
  assert.ok(!headers().includes('stock') && !headers().includes('notes'))
  await app.click(app.button('Columns'))
  await app.click(app.$('[data-columns-menu] input[aria-label=notes]'))
  assert.ok(storage.getItem(base + ':view:recent'))
  await app.click(app.button('Reset'))
  assert.equal(storage.getItem(base + ':view:recent'), null)
  assert.ok(storage.getItem(base + ':view:mine') && storage.getItem(base))
  await select('plain')
  assert.ok(headers().includes('notes'))
  await select('mine')
  assert.ok(headers().includes('stock'))
})

// ── A column's tooltip ──────────────────────────────────────────────────────────────────────────

const tipFields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
  field('title', { type: 'string' }, { show_in_list: true, kind: 'string', sortable: true, hints: { tooltip: 'What the reader sees first', truncate: 5 } }),
  field('stock', { type: 'integer' }, { show_in_list: true, kind: 'integer', hints: { tooltip: 'Units on hand' } }),
  field('note', { type: ['string', 'null'] }, { show_in_list: true, kind: 'string' }),
]
const tipRows = () => [{ id: 1, title: 'A long headline', stock: 4, note: 'n' }]
const headerOf = (app, label) => app.$$('thead th').find((th) => th.textContent.startsWith(label))

test('a column\'s tooltip is a focusable button beside its header that keyboards and screen readers reach', async () => {
  const app = await mount('/resources/articles', manifest({ fields: tipFields() }), () => listPage(tipRows()))
  const tips = app.$$('thead [data-column-tip]')
  assert.deepEqual(tips.map((tip) => tip.getAttribute('aria-label')), ['About title', 'About stock'], 'only the columns that have one')
  const title = headerOf(app, 'title')
  const tip = title.querySelector('[data-column-tip]')
  const sort = title.querySelector('button[aria-label="Sort by title"]')
  assert.ok(sort, 'the sort button stays')
  assert.ok(!sort.contains(tip), 'beside the sort button, not inside it')
  assert.equal(tip.tagName, 'BUTTON')
  assert.equal(tip.getAttribute('type'), 'button')
  const description = app.dom.window.document.getElementById(tip.getAttribute('aria-describedby'))
  assert.equal(description?.textContent, 'What the reader sees first', 'its text is the button\'s description')
  assert.equal(tip.getAttribute('title'), 'What the reader sees first', 'and a mouse hover shows it too')
  assert.ok(headerOf(app, 'stock').querySelector('[data-column-tip]'), 'a column that can\'t sort has one too')

  // A click (a tap, Enter, Space) opens the text; Escape closes it and gives focus back.
  const before = app.calls.length
  tip.focus()
  await app.click(tip)
  const box = app.$('[role=dialog][aria-label="About title"]')
  assert.equal(box?.textContent, 'What the reader sees first')
  assert.equal(tip.getAttribute('aria-expanded'), 'true')
  await press(app, 'Escape', tip)
  assert.ok(app.$('[role=dialog][aria-label="About title"]') === null, 'Escape closes it')
  assert.ok(app.dom.window.document.activeElement === tip, 'focus is back on the button')
  assert.equal(app.calls.slice(before).filter((call) => call.path.includes('sort=')).length, 0, 'opening it never sorts')
  assert.equal(app.dom.window.location.search, '', 'and leaves the URL alone')
})

test('a column\'s tooltip leaves its cells\' own full-value titles alone', async () => {
  const app = await mount('/resources/articles', manifest({ fields: tipFields() }), () => listPage(tipRows()))
  const cell = app.$$('tbody tr')[0].querySelectorAll('td')[1]
  assert.equal(cell.querySelector('[title]:not([data-column-tip])')?.getAttribute('title'), 'A long headline', 'the truncated value keeps its full text')
  const values = app.$$('tbody [title]').filter((node) => !node.hasAttribute('data-column-tip'))
  assert.ok(!values.some((node) => node.getAttribute('title') === 'What the reader sees first'), 'no value carries the column\'s text')
})

test('a phone\'s row card offers the column\'s explanation beside its label, by keyboard and by touch', async () => {
  const app = await mount('/resources/articles', manifest({ fields: tipFields() }), () => listPage(tipRows()))
  const before = app.dom.window.location.pathname
  const card = app.$('tbody td[data-label="stock"]')
  assert.match(card.className, /max-sm:block/, 'stock is on the card')
  const tip = card.querySelector('[data-column-tip]')
  assert.ok(tip, 'the card\'s label has the trigger')
  assert.match(tip.parentElement.className, /sm:hidden/, 'only where the header is hidden')
  assert.equal(tip.tagName, 'BUTTON')
  assert.equal(tip.getAttribute('aria-label'), 'About stock')
  assert.equal(app.dom.window.document.getElementById(tip.getAttribute('aria-describedby'))?.textContent, 'Units on hand')
  assert.ok(app.$('tbody td[data-label="note"] [data-column-tip]') === null, 'a column without one has none')
  // A tap opens it without opening the record, and so does a tap inside it.
  await app.click(tip)
  const box = app.$('[role=dialog][aria-label="About stock"]')
  assert.equal(box?.textContent, 'Units on hand')
  await app.click(box.querySelector('p'))
  assert.equal(app.dom.window.location.pathname, before, 'the row stays put')
  // The keyboard reaches it, and Escape gives focus back.
  tip.focus()
  assert.ok(app.dom.window.document.activeElement === tip, 'focusable')
  await press(app, 'Escape', tip)
  assert.ok(app.$('[role=dialog][aria-label="About stock"]') === null, 'Escape closes it')
  assert.ok(app.dom.window.document.activeElement === tip, 'focus is back on the button')
})

test('on a 390 px phone a card\'s title offers its column\'s explanation, as an ordinary field\'s label does', async () => {
  const schema = manifest({ fields: tipFields() })
  schema.resources[0].title_field = 'title'
  const phone = (window) => {
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 390 })
    window.matchMedia = (query) => ({ matches: query === '(max-width: 39.999rem)', addEventListener() {}, removeEventListener() {} })
  }
  const app = await mount('/resources/articles', schema, () => listPage(tipRows()), { before: phone })
  const before = app.dom.window.location.pathname
  const title = app.$('tbody td[data-label="title"]')
  assert.match(title.className, /max-sm:order-\[-1\]/, 'title heads the card')
  const stock = app.$('tbody td[data-label="stock"]')
  assert.match(stock.className, /max-sm:block/, 'stock is on the card')
  for (const [cell, label, text] of [[title, 'title', 'What the reader sees first'], [stock, 'stock', 'Units on hand']]) {
    const tip = cell.querySelector('[data-column-tip]')
    assert.ok(tip, `${label} has the trigger`)
    assert.match(tip.parentElement.className, /sm:hidden/, 'only where the header is hidden')
    assert.equal(tip.getAttribute('aria-label'), `About ${label}`)
    // A tap opens it without opening the record.
    await app.click(tip)
    const box = app.$(`[role=dialog][aria-label="About ${label}"]`)
    assert.equal(box?.textContent, text)
    assert.equal(app.dom.window.location.pathname, before, 'the row stays put')
    await press(app, 'Escape', tip)
    assert.ok(app.$(`[role=dialog][aria-label="About ${label}"]`) === null, 'Escape closes it')
  }
})

test('a column\'s tooltip goes through the language catalog', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { 'Units on hand': 'Единиц на складе' } }
  const app = await mount('/resources/articles', manifest({ fields: tipFields() }), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return path.split('?')[0] === '/resources/articles' ? listPage(tipRows()) : incidental(method, path)
  }, { bootstrap: ruBootstrap })
  const tip = headerOf(app, 'stock').querySelector('[data-column-tip]')
  assert.equal(tip.getAttribute('title'), 'Единиц на складе')
})

test('a related tab\'s header offers the column\'s tooltip too', async () => {
  const schema = m9Manifest()
  const text = schema.resources[1].fields.find((entry) => entry['x-admin'].name === 'text')
  text['x-admin'].hints = { tooltip: 'What the commenter wrote' }
  const comments = [{ id: 1, text: 'c', article_id: 1 }]
  const app = await mount('/resources/articles/records/1?tab=related.comments.article_id', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/comments') ? { body: { data: comments, page: 1, per_page: 10, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : recordReply())
  await waitFor(() => app.$('main thead [data-column-tip]'))
  const tip = app.$('main thead [data-column-tip]')
  assert.equal(tip.getAttribute('aria-label'), 'About text')
  assert.equal(app.dom.window.document.getElementById(tip.getAttribute('aria-describedby'))?.textContent, 'What the commenter wrote')
})
