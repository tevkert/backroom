// SPA tests: dashboards, widgets, metrics, boards and pages.
import { tabTo, enterOn, toastTexts } from './fixtures.mjs'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { NO_ACTORS, RECORD_ACTIONS, auditPage, countOf, current, governance, incidental, isCount, listBody, mount, named, page, record, requestsReply, runView, runsPage, shellRead, sleep, test, testUrl } from './harness.mjs'
import { AWAITING, TRASHED_AT, actionEntry, ago, article, articleSchema, assertRendered, auditRow, auditRows, awaiting, bare, cacheApi, card, chartData, cityLink, completed, dashboardItem, deleteFirstRow, entry, field, fieldLinks, fixture, fmt, go, heading, isRows, keysSchema, layOutCharts, linkManifest, linkedRows, listPage, listWidget, listWidgetItem, m10Manifest, m11Approval, m12Manifest, m17Board, m17Item, m17PageApi, m17PageSchema, m17Saved, m17Section, m17Settings, m17Widget, m17WidgetApi, m17WidgetSchema, m19bApi, m19bChoose, m19bData, m19bFilters, m19bItem, m19bItems, m19bSchema, m27Item, m27Page, m27Slot, m27TabApi, m27Table, m27Tabs, m28bLinked, m30Banner, m30BannerSchema, m31Api, m31Manifest, m31Trigger, m8Manifest, m9Manifest, mainReady, manifest, manyHints, markdownCases, markdownFields, markdownRecord, metricItem, metricSummary, peek, pendingApproval, popTo, recordReply, relatedList, rows3, ruBootstrap, ruCatalog, series, shapes, shellFirst, tabbed, tableData, tile, towns, trashFromRecord, until, valueCard, waitFor, walkTip, widgetCalls, widgetItem, widgetSlot, withCount, withDashboard, withTrash } from './fixtures.mjs'

test('the index pages past an unknown total and filters any filterable field', async () => {
  const rows = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, active: true }))
  const schema = manifest({
    fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true }), field('active', { type: 'boolean' }, { filterable: true, show_in_list: true })],
  })
  const app = await mount('/resources/articles', schema, withCount(() => ({ body: { data: rows, page: 1, per_page: 25, total: null, has_more: true, has_more_exact: true, total_exact: false, labels: {} } }), null))
  assert.equal(app.$('button[aria-label="Next page"]').disabled, false)
  await app.click(app.button('Filter'))
  assert.ok(app.$$('[role=menuitem]').some((item) => item.textContent.includes('active')), 'a filter for the boolean field')
})

test('a finished delete refreshes the page the user is on now', async () => {
  const rows = Array.from({ length: 30 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', articleSchema(), (method, path) => {
    if (isCount(path)) return countOf(30)
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') return { status: 204, body: '', delay: 300 }
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return listPage(rows.slice((page - 1) * 25, page * 25), page, 30)
  })
  await app.click(app.$$('tbody button[aria-label="Open row menu"]')[0])
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  const confirm = [...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete')
  confirm.click()
  await sleep(50)
  await app.click(app.$('button[aria-label="Next page"]'))
  await sleep(500)
  const first = app.$('tbody td a')?.textContent
  assert.equal(first, '26', `page 2 must stay on screen, saw ${first}`)
})

test('typing a search on page 2 sends only the settled query', async () => {
  const rows = Array.from({ length: 30 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', articleSchema(), (method, path) => {
    if (isCount(path)) return countOf(30)
    if (shellRead(method, path)) return incidental(method, path)
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return listPage(rows.slice((page - 1) * 25, page * 25), page, 30)
  })
  await app.click(app.$('button[aria-label="Next page"]'))
  const before = app.calls.length
  await app.type(app.$('input[aria-label="Search"]'), 'h')
  await sleep(400)
  const sent = app.calls.slice(before).filter((call) => isRows(call.path)).map((call) => bare(call.path))
  assert.deepEqual(sent, ['/resources/articles?q=h'])
})

test('clearing a search returns to page 1, not the page before the search', async () => {
  const rows = Array.from({ length: 30 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}` }))
  const app = await mount('/resources/articles', articleSchema(), (method, path) => {
    if (isCount(path)) return countOf(30)
    if (shellRead(method, path)) return incidental(method, path)
    const page = Number(new URLSearchParams(path.split('?')[1]).get('page') ?? 1)
    return listPage(rows.slice((page - 1) * 25, page * 25), page, 30)
  })
  await app.click(app.$('button[aria-label="Next page"]'))
  await app.type(app.$('input[aria-label="Search"]'), 'h')
  await sleep(400)
  const beforeClear = app.calls.length
  await app.type(app.$('input[aria-label="Search"]'), '')
  await sleep(400)
  assert.deepEqual(app.calls.slice(beforeClear).filter((call) => isRows(call.path)).map((call) => bare(call.path)), ['/resources/articles'])
})

test('pages are numbered, per-page comes from the resource, and rows open their record', async () => {
  const rows = Array.from({ length: 25 }, (_, index) => ({ id: index + 1, title: `row ${index + 1}`, status: 'draft', author_id: 7 }))
  const opened = []
  const app = await mount('/resources/articles', m8Manifest(), withCount((method, path) => (isRows(bare(path)) ? { body: { data: rows, page: 1, per_page: 25, total: 100, has_more: true, has_more_exact: true, total_exact: true, labels: { author_id: { 7: 'Jane' } } } } : incidental(method, path)), 100), {
    before: (window) => {
      window.open = (url) => opened.push(url)
    },
  })
  assert.deepEqual(app.$$('main button').filter((button) => /^\d+$/.test(button.textContent)).map((button) => button.textContent), ['1', '2', '3', '4'], 'four pages fit the pager whole')
  const perPage = app.$('select[aria-label="Rows per page"]')
  assert.deepEqual([...perPage.options].map((option) => option.value), ['25', '50'])
  const author = app.$$('tbody a').find((link) => link.textContent === 'Jane')
  assert.equal(author?.getAttribute('href'), '/admin/resources/articles/records/7', 'relations show their label, linked')
  const cell = app.$$('tbody td').find((td) => td.textContent === 'Draft')
  cell.dispatchEvent(new app.dom.window.MouseEvent('click', { bubbles: true, metaKey: true }))
  assert.deepEqual(opened, ['/admin/resources/articles/records/1'])
  cell.dispatchEvent(new app.dom.window.MouseEvent('click', { bubbles: true }))
  await sleep(50)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
})

test('⌘K lists pages offline, searches records after a pause, and opens the chosen one', async () => {
  const app = await mount('/', m8Manifest(), (method, path) =>
    path.startsWith('/search') ? { body: { data: [{ resource: 'articles', id: 3, title: 'Rust in production', subtitle: 'draft' }] } } : incidental(method, path))
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  const options = () => app.$$('[role=option]').map((option) => option.textContent)
  assert.ok(options().some((text) => text.includes('Articles')) && options().some((text) => text.includes('New article')), options().join('|'))
  const input = app.$('input[role=combobox]')
  await app.type(input, 'r')
  await app.type(input, 'ru')
  await sleep(250)
  assert.deepEqual(app.calls.filter((call) => call.path.startsWith('/search')).map((call) => call.path), ['/search?q=ru'])
  assert.ok(options()[0].includes('Rust in production'))
  input.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  await sleep(50)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/3')
  assert.ok(app.$('[role=dialog]') === null)
})

test('a record page has a header, panels, a pending banner, and tabs in the URL', async () => {
  const comments = Array.from({ length: 10 }, (_, index) => ({ id: index + 1, text: `comment ${index + 1}`, article_id: 1 }))
  const audit = [
    { id: 'e2', trace_id: 't', surface: 'mcp', actor_id: 'agent:2', actor_kind: 'agent', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'denied', before: null, after: null, created_at: new Date().toISOString(), requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null },
    { id: 'e1', trace_id: 't', surface: 'web', actor_id: 'user:1', actor_kind: 'human', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'ok', before: { title: 'Old', status: 'draft', updated_at: '2026-01-01T00:00:00Z' }, after: { title: 'Hello', status: 'draft', updated_at: '2026-01-02T00:00:00Z' }, created_at: new Date().toISOString(), requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null },
  ]
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/approvals?')) return { body: { data: [pendingApproval], actors: NO_ACTORS } }
    if (path.startsWith('/resources/comments')) return { body: { data: comments, page: path.includes('page=2') ? 2 : 1, per_page: 10, total: 15, has_more: !path.includes('page=2'), has_more_exact: true, total_exact: true, labels: {} } }
    if (path.startsWith('/audit')) return { body: { data: audit, page: 1, per_page: 20, total: 2, actors: NO_ACTORS } }
    return recordReply()
  })
  const cards = app.$$('main h2').map((heading) => heading.textContent)
  assert.deepEqual(cards, ['Details', 'Content'], 'fields without a panel come first, under Details')
  assert.ok(app.$('h1').parentElement.textContent.includes('Published'), 'the badge field sits by the title')
  assert.match(app.$('main').textContent, /updated 3 min/)
  const banner = app.$('[role=status]')
  assert.match(banner.textContent, /agent:9bot asked to publish/)
  assert.equal(banner.querySelector('a').getAttribute('href'), '/admin/approvals/a1')

  await app.click(app.$('button[aria-label="More"]'))
  assert.deepEqual(app.$$('[role=menuitem]').map((item) => item.textContent), ['Publish', 'Delete'])
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)

  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/comments')).length, 0, 'related lists load when opened')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Comments'))
  assert.equal(app.dom.window.location.search, '?tab=related.comments.article_id')
  assert.equal(app.calls.at(-1).path, '/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1&per_page=10&fields=text%2Cid%2Carticle_id')
  assert.equal(app.$$('a').find((link) => link.textContent === 'View all →').getAttribute('href'), '/admin/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1')
  assert.equal(app.button('New comment') !== undefined, true)
  await app.click(app.$$('main button').find((button) => button.textContent === '2'))
  assert.match(app.dom.window.location.search, /page=2/)
  assert.equal(app.calls.at(-1).path, '/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1&per_page=10&page=2&fields=text%2Cid%2Carticle_id')
  app.dom.window.history.back()
  await sleep(250)
  assert.equal(app.dom.window.location.search, '?tab=related.comments.article_id', 'Back returns to page 1')

  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Activity'))
  assert.equal(app.calls.at(-1).path, '/audit?resource=articles&record=1&page=1&per_page=20')
  const text = app.$('main').textContent
  assert.match(text, /agent:2 was refused changing this article/)
  assert.match(text, /user:1 changed title(?!,)/, 'only the values that differ, without automatic timestamps')
  assert.match(text, /Old→Hello/)
})

test('a related list without a total pages with Previous and Next', async () => {
  const comments = Array.from({ length: 10 }, (_, index) => ({ id: index + 1, text: `c${index}`, article_id: 1 }))
  const app = await mount('/resources/articles/records/1?tab=related.comments.article_id', m9Manifest(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/comments') ? { body: { data: comments, page: 1, per_page: 10, total: null, has_more: true, has_more_exact: true, total_exact: false, labels: {} } } : recordReply())
  assert.ok(app.$('button[aria-label="Next page"]') && !app.$('button[aria-label="Next page"]').disabled)
  assert.match(app.$('main').textContent, /Page 1/)
})

test('index cards show metrics and change their range', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary()]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem()] } }
    if (path.startsWith('/metrics/articles/awaiting')) return { body: { data: metricItem({ value: 9, range: '90d', change: null, previous: 0 }) } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const card = app.$('[aria-label="Awaiting review"]')
  assert.match(card.textContent, /3/)
  assert.match(card.textContent, /▲ 50 %/)
  const select = card.querySelector('select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '90d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
  assert.ok(app.calls.some((call) => call.path === '/metrics/articles/awaiting?range=90d'), 'the card asks its own route')
  assert.match(app.$('[aria-label="Awaiting review"]').textContent, /9/)
})

test('the index strip shows metrics then list widgets, and synced items follow the list', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'listed', label: 'Listed', sync: true })]
  schema.resources[0].list_widgets = [listWidget('shown', 'Shown', true), listWidget('everything', 'Everything', false)]
  const app = await mount('/resources/articles?q=late', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/metrics/articles?') || path === '/metrics/articles') return { body: { data: [metricItem(), metricItem({ name: 'listed', label: 'Listed', value: 7 })] } }
    if (path.startsWith('/resources/articles/list-widgets/shown')) return { body: listWidgetItem('shown', 'Shown', path.includes('q=early') ? 2 : 4) }
    if (path.startsWith('/resources/articles/list-widgets/everything')) return { body: listWidgetItem('everything', 'Everything', 40) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const slots = app.$$('[data-slot]').map((slot) => slot.dataset.slot)
  assert.deepEqual(slots, ['metric:articles:awaiting', 'metric:articles:listed', 'list:articles:shown', 'list:articles:everything'])
  assert.match(app.$('[data-slot="list:articles:shown"]').textContent, /4/)
  assert.match(app.$('[data-slot="list:articles:everything"]').textContent, /40/)
  const reads = (prefix) => app.calls.filter((call) => call.path.startsWith(prefix)).map((call) => call.path)
  assert.deepEqual(reads('/metrics/articles'), ['/metrics/articles?q=late'], 'a synced metric sends the list query with the strip')
  assert.deepEqual(reads('/resources/articles/list-widgets/shown'), ['/resources/articles/list-widgets/shown?q=late'])
  assert.deepEqual(reads('/resources/articles/list-widgets/everything'), ['/resources/articles/list-widgets/everything'])
  // Paging and sort never reach the strip.
  popTo(app, '/resources/articles?q=late&page=2&sort=-title')
  await sleep(250)
  assert.equal(reads('/resources/articles/list-widgets/shown').length, 1)
  // A new search refetches the synced items only.
  popTo(app, '/resources/articles?q=early')
  await sleep(250)
  assert.deepEqual(reads('/resources/articles/list-widgets/shown'), ['/resources/articles/list-widgets/shown?q=late', '/resources/articles/list-widgets/shown?q=early'])
  assert.equal(reads('/resources/articles/list-widgets/everything').length, 1, 'an unsynced item keeps its key')
  assert.deepEqual(reads('/metrics/articles'), ['/metrics/articles?q=late', '/metrics/articles?q=early'])
  assert.match(app.$('[data-slot="list:articles:shown"]').textContent, /2/)
})

test('a synced card poll stays in its own list strip, and an unsynced one reaches every strip', async () => {
  const counts = {}
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ poll: 5 }), metricSummary({ name: 'listed', label: 'Listed', sync: true, poll: 5 })]
  const early = '2026-12-03T08:00:00Z'
  const late = '2026-12-03T11:00:00Z'
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    counts[path] = (counts[path] ?? 0) + 1
    if (path === '/metrics/articles') return { body: { data: [metricItem({ computed_at: early }), metricItem({ name: 'listed', label: 'Listed', value: 7, computed_at: early })] } }
    if (path === '/metrics/articles?q=late') return { body: { data: [metricItem({ computed_at: early }), metricItem({ name: 'listed', label: 'Listed', value: 5, computed_at: early })] } }
    if (path === '/metrics/articles/awaiting') return { body: { data: metricItem({ value: 9, computed_at: late }) } }
    if (path === '/metrics/articles/listed') return { body: { data: metricItem({ name: 'listed', label: 'Listed', value: 8, computed_at: late }) } }
    if (path === '/metrics/articles/listed?q=late') return { body: { data: metricItem({ name: 'listed', label: 'Listed', value: 6, computed_at: late }) } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const value = (key, metric) => peek(app, key)?.data.find((item) => item.metric === metric)?.data.value
  const waitFor = async (path) => {
    for (let waited = 0; !counts[path] && waited < 8000; waited += 20) await sleep(20)
    await sleep(50)
  }
  await waitFor('/metrics/articles/listed')
  assert.equal(value(['metrics', 'articles'], 'listed'), 8, 'the unfiltered poll lands in the unfiltered strip')
  popTo(app, '/resources/articles?q=late')
  await sleep(150)
  assert.equal(counts['/metrics/articles/listed?q=late'], undefined, 'checked before the filtered card polls')
  assert.equal(value(['metrics', 'articles', 'q=late'], 'listed'), 5, 'the filtered strip never takes the unfiltered card')
  await waitFor('/metrics/articles/listed?q=late')
  assert.equal(value(['metrics', 'articles', 'q=late'], 'listed'), 6, 'the filtered poll lands in the filtered strip')
  assert.equal(value(['metrics', 'articles'], 'listed'), 8, 'and never in the unfiltered one')
  const awaiting = counts['/metrics/articles/awaiting']
  for (let waited = 0; counts['/metrics/articles/awaiting'] === awaiting && waited < 8000; waited += 20) await sleep(20)
  await sleep(50)
  assert.equal(value(['metrics', 'articles', 'q=late'], 'awaiting'), 9, 'an unsynced poll reaches the filtered strip')
  assert.equal(value(['metrics', 'articles'], 'awaiting'), 9, 'and the unfiltered one')
  assert.match(app.$('[data-slot="metric:articles:listed"]').textContent, /6/)
})

test('a metric range that fails to load says so in its own card', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem(), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] } }
    if (path.startsWith('/metrics/articles/awaiting')) return { status: 500, body: { error: { code: 'internal', message: 'The metric failed.' } } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const select = app.$('[aria-label="Awaiting review"] select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '90d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
  assert.match(app.$('[aria-label="Awaiting review"]').textContent, /The metric failed\./)
  assert.match(app.$('[aria-label="Drafts"]').textContent, /4/, 'the other card stays')
})

test('a dashboard metric range that fails says so in its card', async () => {
  const app = await mount('/', withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), dashboardItem()]), (method, path) => {
    if (path === '/governance') return { body: governance({ waiting: { count: 0, oldest: null }, agent_actions: null, refused: null, active_tokens: null }) }
    if (path === AWAITING) return { body: { data: metricItem() } }
    if (path.startsWith(`${AWAITING}?range=`)) return { status: 500, body: { error: { code: 'internal', message: 'The metric failed.' } } }
    return incidental(method, path)
  })
  const select = app.$('[aria-label="Awaiting review"] select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '90d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
  assert.match(app.$('[aria-label="Awaiting review"]').textContent, /The metric failed\./)
})

test('⌘K says what it lists: pages, create, and records', async () => {
  const app = await mount('/', m8Manifest(), incidental)
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  const placeholder = app.$('input[role=combobox]').placeholder
  assert.doesNotMatch(placeholder, /action/i)
  assert.match(placeholder, /page/i)
  assert.match(placeholder, /record/i)
})

test('under a strict CSP the accent style carries the page\'s nonce', async () => {
  const app = await mount('/', m10Manifest(), incidental, {
    bootstrap: { accent: '#4f46e5' },
    before: (window) => {
      const script = window.document.createElement('script')
      script.setAttribute('nonce', 'n0nce')
      window.document.head.append(script)
    },
  })
  const style = app.$('#backroom-accent')
  assert.ok(style, 'the accent style is there')
  assert.equal(style.nonce || style.getAttribute('nonce'), 'n0nce')
})

test('the ID column turns on, list_columns keep their order, and pages past the window read as Page n', async () => {
  const schema = m12Manifest({ list_columns: ['status', 'title'] })
  const app = await mount('/resources/articles?page=5', schema, (method, path) => {
    if (path.startsWith('/resources/articles/count')) return { body: { total: 50, exact: false } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello', status: 'draft' }], true)
  })
  await sleep(100)
  const headers = () => app.$$('thead th').map((th) => th.textContent.trim()).filter((text) => text && text !== 'Row actions')
  assert.deepEqual(headers(), ['status', 'title'])
  assert.match(app.$('main').textContent, /Page 5/, 'past the counted window the pager shows the page')
  const plain = m12Manifest()
  plain.resources[0].fields[0]['x-admin'].list_optional = true
  const second = await mount('/resources/articles', plain, () => page([{ id: 1, title: 'Hello', status: 'draft' }]))
  await second.click(second.button('Columns'))
  const id = second.$('[data-columns-menu] input[aria-label="id"]')
  assert.ok(id, 'the key is offered')
  id.click()
  await sleep(200)
  const shown = second.$$('thead th').map((th) => th.textContent.trim())
  assert.ok(shown.includes('id'), `the key shows once turned on: ${shown}`)
})
/** Records every element matching `selector` that ever appears under `root`. */
function watchFor(app, selector) {
  const seen = []
  const observer = new app.dom.window.MutationObserver(() => {
    if (app.$(selector)) seen.push(selector)
  })
  observer.observe(app.dom.window.document.body, { subtree: true, childList: true, attributes: true })
  return { seen, stop: () => observer.disconnect() }
}

test('a 20 ms gate paints the new page with its data and no placeholder frame', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage(auditRows('a', 3)), delay: 20 } : incidental(method, path)))
  const pending = watchFor(app, 'main [data-pending]')
  go(app, 'Audit')
  await sleep(10)
  assert.equal(heading(app), 'Dashboard', 'the old page is held')
  await sleep(150)
  pending.stop()
  assert.equal(heading(app), 'Audit log')
  assert.deepEqual(pending.seen, [], 'no frame of placeholders')
  assert.equal(app.$$('main section li').length, 3)
})

test('two quick clicks end on the second page and never show the first', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/tokens') return { body: { data: [], actors: NO_ACTORS }, delay: 300 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('a', 2)), delay: 300 }
    return incidental(method, path)
  })
  const seen = new Set()
  const timer = setInterval(() => seen.add(heading(app)), 5)
  go(app, 'Tokens')
  await sleep(20)
  go(app, 'Audit')
  await sleep(500)
  clearInterval(timer)
  assert.equal(heading(app), 'Audit log')
  assert.ok(!seen.has('Tokens'), [...seen].join('|'))
})

test('a preload that settles before its page mounts is not fetched again', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/tokens' ? { body: { data: [], actors: NO_ACTORS }, delay: 20 } : incidental(method, path)))
  go(app, 'Tokens')
  await sleep(300)
  assert.equal(heading(app), 'Tokens')
  assert.equal(app.calls.filter((call) => call.path === '/tokens').length, 1)
})

test('a strip reply that omits a metric revokes it', async () => {
  let strips = 0
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: strips++ ? [metricItem()] : [metricItem(), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] } }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  go(app, 'Dashboard')
  await sleep(100)
  go(app, 'Articles')
  await sleep(150)
  assert.match(app.$('[data-slot="metric:articles:drafts"]').textContent, /Not available/)
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, 2)
})

test('a write on a resource refetches its metric strip', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary()]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'PATCH' || method === 'DELETE') return { status: 204, body: '' }
    if (path === '/metrics/articles') return { body: { data: [metricItem()] } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const before = app.calls.filter((call) => call.path === '/metrics/articles').length
  await app.click(app.$$('tbody button[aria-label="Open row menu"]')[0])
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  await sleep(100)
  assert.equal(app.calls.filter((call) => call.path === '/metrics/articles').length, before + 1)
})

test('a write on a resource refetches its list widgets', async () => {
  const schema = m10Manifest()
  schema.resources[0].list_widgets = [listWidget('everything', 'Everything', false)]
  let deleted = false
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'PATCH' || method === 'DELETE') {
      deleted = true
      return { status: 204, body: '' }
    }
    if (path.startsWith('/resources/articles/list-widgets/everything')) return { body: listWidgetItem('everything', 'Everything', deleted ? 39 : 40) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  assert.match(app.$('[data-slot="list:articles:everything"]').textContent, /40/)
  await app.click(app.$$('tbody button[aria-label="Open row menu"]')[0])
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  await sleep(150)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/articles/list-widgets/everything')).length, 2)
  assert.match(app.$('[data-slot="list:articles:everything"]').textContent, /39/)
})

test('every placeholder on the migrated pages has a pending region', async () => {
  const slow = (body) => ({ body, delay: 1000 })
  // The trash, trashed-record and duplicate routes too.
  const schema = withTrash(withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), dashboardItem(), widgetSlot('t', 'table'), widgetSlot('k', 'key_value')]))
  schema.resources[0].metrics = [metricSummary()]
  // The many tab and the latest panel: their placeholders follow the record's.
  schema.resources[0].fields.push(field('topics', keysSchema, manyHints('tab')))
  schema.resources[0].related = [
    relatedList({ key: 'latest.articles.id', kind: 'latest', resource: 'articles', field: 'id', label: 'Latest article', columns: null, query_template: 'filter[id][eq]={key}&sort=-id&per_page=1' }),
    relatedList({ key: 'many.topics', kind: 'many', relation: 'topics', resource: 'articles', field: 'topics', label: 'Topics', columns: null }),
  ]
  const reply = (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/resources/articles/records/1') return { ...recordReply(), delay: 300 }
    if (path.startsWith('/audit')) return slow(auditPage([]))
    if (path.startsWith('/approvals')) return slow(named([]))
    if (path === '/tokens') return slow(named([]))
    if (path === '/governance') return slow(governance())
    if (path.startsWith('/runs/')) return slow(named(runView(path.split('/')[2])))
    if (path.startsWith('/runs')) return slow(runsPage([]))
    if (path === '/metrics/articles') return slow({ data: [metricItem()] })
    if (path.startsWith(AWAITING)) return slow({ data: metricItem() })
    if (path.startsWith('/widgets/t')) return slow({ data: widgetItem('t', tableData([], [])) })
    if (path.startsWith('/widgets/k')) return slow({ data: widgetItem('k', { kind: 'key_value', entries: [] }) })
    if (path.startsWith('/resources/articles/records/1/duplicate')) return slow({ data: {}, labels: {}, title: null, omitted: [] })
    if (path.startsWith('/resources/articles/records/1/relations/')) return slow({ ...listBody([]), pivot: {}, relations: {} })
    if (path.startsWith('/resources/articles/records/1?')) return slow(record(article()))
    if (path.startsWith('/resources/articles')) return slow(listBody([]))
    return slow({ data: [] })
  }
  for (const path of ['/', '/audit', '/approvals', '/tokens', '/resources/articles', '/resources/articles/records/1', '/resources/articles/records/1/edit', '/resources/articles?trashed=only', '/resources/articles/records/1?trashed=1', '/resources/articles/new?from=1', '/runs', '/runs?status=active', '/runs/r1', '/resources/articles/records/1?tab=many.topics']) {
    const app = await mount(path, schema, reply, { settle: 0 })
    const scope = 'main'
    // The replies take 1 s: wait (under load too) until the placeholders are in the DOM.
    for (let waited = 0; !app.$(`${scope} .skeleton`) && waited < 800; waited += 5) await sleep(5)
    const skeletons = app.$$(`${scope} .skeleton`)
    assert.ok(skeletons.length > 0, `placeholders on ${path}`)
    assert.ok(skeletons.every((skeleton) => skeleton.closest('[data-pending]')), path)
    // Once the record (300 ms) is in, the latest panel's and the many tab's own placeholders.
    const m16 = { '/resources/articles/records/1': '[data-latest] .skeleton', '/resources/articles/records/1?tab=many.topics': 'main .skeleton' }[path]
    if (m16) {
      for (let waited = 0; app.$('[data-record-header] h1 .skeleton') && waited < 800; waited += 5) await sleep(5)
      await sleep(120)
      const own = app.$$(m16)
      assert.ok(own.length > 0, `relation placeholders on ${path}`)
      assert.ok(own.every((skeleton) => skeleton.closest('[data-pending]')), `relation placeholders pending on ${path}`)
    }
  }
})

test('nothing is inserted above painted content while pages load', async () => {
  const days = [auditRow({ id: 'd1', created_at: new Date().toISOString() }), auditRow({ id: 'd2', created_at: '2026-01-02T12:00:00Z' }), auditRow({ id: 'd3', created_at: '2026-01-01T12:00:00Z' })]
  const schema = withTrash(withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), tile('active_tokens', 'Active tokens'), dashboardItem(), widgetSlot('t', 'table')]))
  const reply = (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/audit?page=2')) return { body: auditPage(days, { page: 2, total: 53 }), delay: 120 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('p1-', 50, { created_at: new Date().toISOString() }), { total: 53 }), delay: 120 }
    if (path === '/governance') return { body: governance({ waiting: { count: 2, oldest: null }, active_tokens: 3 }), delay: 90 }
    if (path === AWAITING) return { body: { data: metricItem() }, delay: 140 }
    if (path.startsWith('/widgets/t')) return { body: { data: widgetItem('t', { kind: 'table', columns: [{ key: 'a', label: 'A', cell: { type: 'text' } }], rows: [['x']], empty_text: null }) }, delay: 160 }
    if (path === '/tokens') return { body: { data: [], actors: NO_ACTORS }, delay: 120 }
    if (path.startsWith('/runs/')) return { body: { data: runView('r1', { note: 'Fetched page 3', progress: { total: 40, done: 12, failed: 1, skipped: 0 } }), actors: NO_ACTORS }, delay: 120 }
    if (path.startsWith('/runs')) return { body: runsPage([runView('r1'), runView('r2', { status: 'succeeded' })]), delay: 120 }
    if (path.startsWith('/approvals')) return { ...requestsReply(path, [m11Approval('a1')]), delay: 120 }
    if (path === '/resources/articles/records/1') return { ...recordReply(), delay: 120 }
    if (path.startsWith('/resources/articles')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 120 }
    return incidental(method, path)
  }
  const violations = []
  /**
   * From the first commit: no node is added or removed before content that was already painted
   * (every connected element with text outside `[data-pending]`, as of the previous mutation
   * batch), except inside `[data-slot]` / `[data-swap]` regions, placeholders, and overlays.
   */
  const guard = (app, path) => {
    const main = app.$('main')
    const snapshot = () => new Set([...main.querySelectorAll('*')].filter((element) => element.textContent.trim() && !element.closest('[data-pending]')))
    let painted = snapshot()
    // The count badge sits in a reserved fixed-width slot beside the title.
    const EXEMPT = '[data-slot], [data-swap], [data-count-badge], .absolute, .sr-only'
    const REPLACED = `${EXEMPT}, [data-pending]`
    const exempt = (node) => (node.nodeType !== 1 ? exempt(node.parentNode) : Boolean(node.closest?.(EXEMPT)))
    const before = (node) => [...painted].some((element) => element.isConnected && !element.contains(node) && (node.compareDocumentPosition(element) & 4))
    const observer = new app.dom.window.MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) if (node.nodeType === 1 && !exempt(node) && before(node)) violations.push(`${path}: added ${node.outerHTML.slice(0, 80)}`)
        const removed = [...record.removedNodes].filter((node) => node.nodeType === 1 && !node.matches(REPLACED))
        if (removed.length && record.nextSibling && painted.has(record.nextSibling) && !exempt(record.target)) violations.push(`${path}: removed before ${record.nextSibling.outerHTML.slice(0, 80)}`)
      }
      painted = snapshot()
    })
    observer.observe(main, { subtree: true, childList: true })
    return observer
  }
  for (const path of ['/', '/audit', '/tokens', '/approvals', '/resources/articles', '/resources/articles/records/1', '/resources/articles?trashed=only', '/runs', '/runs/r1']) {
    const app = await mount(path, schema, reply, { settle: 0 })
    await mainReady(app)
    const observer = guard(app, path)
    await sleep(300)
    if (path === '/audit') {
      // Page 2 spans several days: the keyed region swaps its nodes instead of moving painted rows.
      const swap = app.$('[data-swap]')
      const firstRow = app.$('[data-swap] li')
      assert.match(firstRow.textContent, /p1-0/)
      app.$('button[aria-label="Next page"]').click()
      await sleep(300)
      assert.equal(swap.isConnected, false, 'the page-1 region was replaced, not reused')
      assert.equal(firstRow.isConnected, false, 'no page-1 row moved into page 2')
      assert.equal(app.$$('[data-swap] section').length, 3, 'page 2 has its own day headers')
    }
    observer.disconnect()
  }
  assert.deepEqual(violations, [])
})

test('layout: the manifest\'s columns, flow, spans and rows reach the board; the wide main only past 4 columns', async () => {
  const items = [dashboardItem({ span: 'full', rows: 2 })]
  const one = await mount('/', withDashboard(m10Manifest(), items, { columns: 1, flow: 'rows' }), (method, path) => (path === AWAITING ? { body: { data: metricItem() } } : incidental(method, path)))
  const board = one.$('.board')
  assert.equal(board.dataset.max, '1')
  assert.equal(board.dataset.flow, 'rows')
  assert.equal(one.$('[data-slot]').dataset.span, 'full')
  assert.equal(one.$('[data-slot]').style.getPropertyValue('--rows'), '2')
  assert.ok(one.$('main').dataset.wide === undefined)
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.board\[data-max="1"\]>\.board-grid\{--cols:1\}/, 'a one-column board never grows a second column')
  assert.match(css, /\[data-flow=(")?dense(")?\]>\.board-grid\{grid-auto-flow:(row )?dense\}/)
  const six = await mount('/', withDashboard(m10Manifest(), items, { columns: 6 }), (method, path) => (path === AWAITING ? { body: { data: metricItem() } } : incidental(method, path)))
  assert.equal(six.$('.board').dataset.flow, 'dense')
  assert.equal(six.$('main').dataset.wide, 'true')
})

test('charts: a Table toggle, legend toggles for several series, patterns past six, and a live region', async () => {
  const series = Array.from({ length: 8 }, (_, index) => ({ key: `s${index}`, label: `Series ${index + 1}`, values: [index, index + 1, index + 2], tone: null }))
  const schema = withDashboard(m10Manifest(), [widgetSlot('one', 'chart'), widgetSlot('many', 'chart')])
  const app = await mount('/', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/widgets/one')) return { body: { data: widgetItem('one', chartData()) } }
    return { body: { data: widgetItem('many', chartData({ series })) } }
  })
  assert.ok(app.$('[data-slot="one"] [role=group][aria-label=Series]') === null, 'no legend for one series')
  const legend = app.$$('[data-slot="many"] [role=group][aria-label=Series] button')
  assert.equal(legend.length, 8)
  assert.ok(legend.every((button) => button.getAttribute('aria-pressed') === 'true'))
  assert.deepEqual(legend.map((button) => Boolean(button.querySelector('[data-patterned]'))), [false, false, false, false, false, false, true, true])
  const dashed = app.$$('[data-slot="many"] svg.ts-chart path[stroke-dasharray]')
  assert.ok(dashed.length >= 2, 'series 7 and 8 are dashed')
  await app.click(legend[0])
  assert.equal(legend[0].getAttribute('aria-pressed'), 'false')

  const svg = app.$('[data-slot="one"] svg.ts-chart')
  const live = app.$('[data-slot="one"] .chart-view [role=status]')
  assert.equal(live.getAttribute('aria-live'), 'polite')
  assert.equal(svg.getAttribute('tabindex'), '0', 'the chart takes focus')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
  await sleep(30)
  assert.match(live.textContent, /Orders 5/, live.textContent)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.equal(live.textContent, '')

  await app.click(app.$('[data-slot="one"] button[aria-label="Table for one"]'))
  const rows = app.$$('[data-slot="one"] table tbody tr').map((row) => row.textContent)
  assert.equal(rows.length, 3)
  assert.match(rows[1], /5/)
})

test('a scatter draws a dot per point (rings past six series), names its nearest point, walks points in x order, and tables them', async () => {
  const point = (x, y, label) => (label ? { x, y, label } : { x, y })
  const scatter = (list) => chartData({ chart: 'scatter', x: { type: 'number' }, categories: [], total: null, format: fmt.percent(0), x_format: fmt.number(0), x_label: 'Price', y_label: 'Margin', series: list })
  const two = scatter([
    { key: 's1', label: 'Mugs', values: [], tone: null, points: [point(9, 0.25), point(4, 0.4, 'Blue mug')] },
    { key: 's2', label: 'Cups', values: [], tone: null, points: [point(6, 0.5, 'Espresso cup')] },
  ])
  const eight = scatter(Array.from({ length: 8 }, (_, at) => ({ key: `s${at + 1}`, label: `Shelf ${at + 1}`, values: [], tone: null, points: [point(at, at / 10)] })))
  const schema = withDashboard(m10Manifest(), [widgetSlot('dots', 'chart'), widgetSlot('rings', 'chart')])
  const app = await mount('/', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/widgets/dots')) return { body: { data: widgetItem('dots', two) } }
    return { body: { data: widgetItem('rings', eight) } }
  })
  await until(() => app.$('[data-slot="rings"] svg.ts-chart circle'))
  const dots = app.$$('[data-slot="dots"] svg.ts-chart .ts-chart__marks circle')
  assert.equal(dots.length, 3, 'a dot per point')
  const rings = app.$$('[data-slot="rings"] svg.ts-chart .ts-chart__marks circle')
  assert.equal(rings.length, 8)
  const hollow = rings.filter((circle) => /surface/.test(circle.getAttribute('fill') ?? circle.style.fill ?? ''))
  assert.equal(hollow.length, 2, 'series 7 and 8 are rings')

  const svg = app.$('[data-slot="dots"] svg.ts-chart')
  const live = app.$('[data-slot="dots"] .chart-view [role=status]')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  // Focus lands on the first point in x order; the arrows walk on from it.
  const seen = [live.textContent]
  for (let step = 0; step < 2; step += 1) {
    svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    await sleep(30)
    seen.push(live.textContent)
  }
  assert.deepEqual(seen, ['Blue mug: Price 4, Margin 40%', 'Espresso cup: Price 6, Margin 50%', 'Mugs: Price 9, Margin 25%'])
  const card = app.$('.chart-tip [data-tip-card]')
  assert.ok(card, 'a tip')
  assert.equal(card.querySelector('[data-tip-title]').textContent, 'Mugs')
  assert.ok(card.querySelector('[data-tip-row] svg'), 'with the series swatch')
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.equal(live.textContent, '')

  await app.click(app.$('[data-slot="dots"] button[aria-label="Table for dots"]'))
  const heads = app.$$('[data-slot="dots"] table thead th').map((head) => head.textContent)
  assert.deepEqual(heads, ['Series', 'Label', 'Price', 'Margin'])
  const rows = app.$$('[data-slot="dots"] table tbody tr').map((row) => [...row.children].map((cell) => cell.textContent))
  assert.deepEqual(rows, [['Mugs', 'Blue mug', '4', '40%'], ['Mugs', '', '9', '25%'], ['Cups', 'Espresso cup', '6', '50%']])
})

test('a scatter without an x format reads its x as a plain number, whatever the y format', async () => {
  const data = chartData({
    chart: 'scatter', x: { type: 'number' }, categories: [], total: null, format: fmt.percent(0), x_format: null, x_label: 'Price', y_label: 'Margin',
    series: [{ key: 's1', label: 'Mugs', values: [], tone: null, points: [{ x: 4, y: 0.4, label: 'Blue mug' }] }],
  })
  const schema = withDashboard(m10Manifest(), [widgetSlot('plain', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('plain', data) } })))
  await until(() => app.$('[data-slot="plain"] svg.ts-chart .ts-chart__marks circle'))
  const svg = app.$('[data-slot="plain"] svg.ts-chart')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  assert.equal(app.$('[data-slot="plain"] .chart-view [role=status]').textContent, 'Blue mug: Price 4, Margin 40%')
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await app.click(app.$('[data-slot="plain"] button[aria-label="Table for plain"]'))
  const rows = app.$$('[data-slot="plain"] table tbody tr').map((row) => [...row.children].map((cell) => cell.textContent))
  assert.deepEqual(rows, [['Blue mug', '4', '40%']])
})

test('a scatter tip names a point only when the pointer is near it', async () => {
  const data = chartData({
    chart: 'scatter', x: { type: 'number' }, categories: [], total: null, format: fmt.number(0), x_format: fmt.number(0),
    series: [{ key: 's1', label: 'Dots', values: [], tone: null, points: [{ x: 0, y: 0, label: 'Low' }, { x: 100, y: 100, label: 'High' }] }],
  })
  const schema = withDashboard(m10Manifest(), [widgetSlot('far', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('far', data) } })), { before: layOutCharts })
  await until(() => app.$('[data-slot="far"] svg.ts-chart .ts-chart__marks circle'))
  const svg = app.$('[data-slot="far"] .chart-view svg.ts-chart')
  const dots = app.$$('[data-slot="far"] svg.ts-chart .ts-chart__marks circle').map((dot) => ({ x: Number(dot.getAttribute('cx')), y: Number(dot.getAttribute('cy')) }))
  assert.equal(dots.length, 2)
  const hover = async (x, y) => {
    svg.dispatchEvent(new app.dom.window.MouseEvent('pointermove', { clientX: 100 + x, clientY: 100 + y, bubbles: true }))
    await sleep(20)
    const tip = app.$('.chart-tip')
    return tip && !tip.hidden ? tip.getAttribute('aria-label') : ''
  }
  // Halfway between the two dots, far from both: no tip.
  assert.ok(Math.hypot(dots[1].x - dots[0].x, dots[1].y - dots[0].y) > 100, 'the dots are far apart')
  assert.equal(await hover((dots[0].x + dots[1].x) / 2, (dots[0].y + dots[1].y) / 2), '')
  // On a dot: its tip.
  assert.match(await hover(dots[0].x + 2, dots[0].y), /Low|High/)
})

test('a chart repaints on a theme change without re-rendering', async () => {
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('one', 'chart')]), (method, path) => (path.startsWith('/widgets/one') ? { body: { data: widgetItem('one', chartData()) } } : incidental(method, path)))
  const renders = app.dom.window.__backroomChartRenders
  assert.ok(renders > 0)
  assert.match(app.$('[data-slot="one"] svg.ts-chart path').getAttribute('stroke'), /var\(--chart-1\)/, 'colours are CSS variables')
  await app.click(app.$('button[aria-label="Toggle theme"]'))
  assert.equal(app.dom.window.__backroomChartRenders, renders)
})

test('a poll with only a newer computed_at does not re-render the chart', async () => {
  let calls = 0
  const schema = withDashboard(m10Manifest(), [widgetSlot('c', 'chart', { poll: 5 })])
  const app = await mount('/', schema, (method, path) =>
    path.startsWith('/widgets/c') ? { body: { data: widgetItem('c', chartData(), { computed_at: `2026-12-03T1${calls++}:00:00Z` }) } } : incidental(method, path))
  const renders = app.dom.window.__backroomChartRenders
  const updated = () => app.$('[data-slot="c"] span[title^="Updated"]')?.getAttribute('title')
  const first = updated()
  assert.ok(first)
  await sleep(5800)
  assert.equal(calls, 2, 'it polled')
  assert.equal(app.dom.window.__backroomChartRenders, renders, 'the body did not re-render')
  assert.notEqual(updated(), first, 'the "updated" time moved on')
})

test('series start hidden as the server says, and a total line draws over stacked bars', async () => {
  const stacked = chartData({
    chart: 'bar', stacked: true, total_line: true, totals: ['4', '2', '7'],
    series: [{ key: 'a', label: 'A', values: ['3', '1', '6'], tone: null }, { key: 'b', label: 'B', values: ['1', '1', '1'], hidden: true, tone: null }],
  })
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('s', 'chart')]), (method, path) => (path.startsWith('/widgets/s') ? { body: { data: widgetItem('s', stacked) } } : incidental(method, path)))
  const legend = app.$$('[data-slot="s"] [role=group][aria-label=Series] button')
  assert.deepEqual(legend.map((button) => button.getAttribute('aria-pressed')), ['true', 'false'], 'B starts hidden')
  // The line is labelled "Total" in the legend, as a fixed entry after the series.
  assert.equal(app.$('[data-slot="s"] [role=group][aria-label=Series] [data-legend="total"]')?.textContent, 'Total')
  const line = app.$('[data-slot="s"] svg.ts-chart [data-ts-key^="total-line"] path')
  assert.ok(line, 'the total line is drawn')
  assert.equal(line.getAttribute('d').split('L').length, 3, 'one point per category')
  // The line reads the server's totals (hidden series included), not the visible stack.
  const bars = app.$$('[data-slot="s"] svg.ts-chart rect[data-ts-key^="bar-y"]')
  assert.equal(bars.length, 3, 'only A is drawn')
  assert.ok(Number(line.getAttribute('d').split(',')[1].split('L')[0]) < Number(bars[0].getAttribute('y')), 'the total (4) sits above A (3)')

  const plain = { ...stacked, total_line: false, totals: null }
  const other = await mount('/', withDashboard(m10Manifest(), [widgetSlot('s', 'chart')]), (method, path) => (path.startsWith('/widgets/s') ? { body: { data: widgetItem('s', plain) } } : incidental(method, path)))
  assert.ok(other.$('[data-slot="s"] svg.ts-chart [data-ts-key^="total-line"]') === null, 'no line unless asked')
  assert.ok(other.$('[data-slot="s"] [data-legend="total"]') === null, 'and no Total entry')
})

test('hourly categories read on the panel clock, and the repeated hour shows its offset', async () => {
  // 25 Oct 2026 in Amsterdam: 02:00 happens twice (CEST, then CET).
  const hourly = chartData({
    x: { type: 'instant', bucket: 'hour' },
    categories: ['2026-10-24T23:00:00Z', '2026-10-25T00:00:00Z', '2026-10-25T01:00:00Z', '2026-10-25T02:00:00Z'],
    series: [{ key: 'views', label: 'Views', values: ['1', '2', '3', '4'], tone: null }],
  })
  const schema = withDashboard(m10Manifest(), [widgetSlot('h', 'chart')])
  schema.panel = { ...schema.panel, timezone: 'Europe/Amsterdam' }
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/h') ? { body: { data: widgetItem('h', hourly) } } : incidental(method, path)))
  await app.click(app.$('[data-slot="h"] button[aria-label="Table for h"]'))
  const rows = app.$$('[data-slot="h"] table tbody th').map((cell) => cell.textContent)
  assert.equal(rows.length, 4)
  assert.match(rows[0], /1:00/, rows[0])
  assert.match(rows[1], /2:00.*GMT\+2/, rows[1])
  assert.match(rows[2], /2:00.*GMT\+1/, rows[2])
  assert.match(rows[3], /3:00.*GMT\+1/, rows[3])
  assert.equal(app.$('[data-slot="h"] table thead th').textContent, 'Date')
})

test('the total line reads its own totals, draws on horizontal bars, and a repeated label keeps its own bar', async () => {
  const stacked = chartData({
    chart: 'bar', stacked: true, total_line: true, totals: ['4', '2', '7'],
    series: [{ key: 'a', label: 'A', values: ['3', '1', '6'], tone: null }, { key: 'b', label: 'B', values: ['1', '1', '1'], hidden: true, tone: null }],
  })
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('s', 'chart'), widgetSlot('h', 'chart')]), (method, path) => {
    if (path.startsWith('/widgets/s')) return { body: { data: widgetItem('s', stacked) } }
    if (path.startsWith('/widgets/h')) return { body: { data: widgetItem('h', { ...stacked, horizontal: true }) } }
    return incidental(method, path)
  })
  // The tooltip says the line's total (2 on Dec 2, with hidden B), not the visible stack's (1).
  const svg = app.$('[data-slot="s"] svg.ts-chart')
  const live = app.$('[data-slot="s"] .chart-view [role=status]')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
  await sleep(30)
  assert.match(live.textContent, /A 1, total 2$/, live.textContent)
  assert.ok(app.$('[data-slot="h"] svg.ts-chart [data-ts-key^="total-line"] path'), 'horizontal stacked bars draw the total line')

  // A text group literally named `Other` beside the remainder: two bars, two labels.
  const groups = chartData({
    chart: 'bar', horizontal: true, x: { type: 'category' }, categories: ['Other', 'web', 'Other'],
    series: [{ key: 's1', label: 'Amounts', values: ['5', '4', '-3'], tone: null }], total: null,
  })
  const other = await mount('/', withDashboard(m10Manifest(), [widgetSlot('g', 'chart')]), (method, path) => (path.startsWith('/widgets/g') ? { body: { data: widgetItem('g', groups) } } : incidental(method, path)))
  const bars = other.$$('[data-slot="g"] svg.ts-chart rect[data-ts-key^="bar"]')
  assert.equal(bars.length, 3, 'one bar per category')
  const ticks = other.$$('[data-slot="g"] svg.ts-chart text').map((text) => text.textContent).filter((text) => text === 'Other')
  assert.equal(ticks.length, 2, 'both read Other')
})

test('each strip metric keeps its own freshness, and a failed first card poll shows its icon over the strip value', async () => {
  let polls = 0
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ poll: 5 }), metricSummary({ name: 'drafts', label: 'Drafts', poll: null })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem({ computed_at: '2026-12-03T08:00:00Z' }), metricItem({ name: 'drafts', label: 'Drafts', value: 4, computed_at: '2026-12-03T09:00:00Z' })] } }
    if (path.startsWith('/metrics/articles/awaiting')) {
      polls++
      return polls === 1 ? { status: 500, body: { error: { code: 'internal_error', message: 'Down.', trace_id: 'trace-poll-1' } } } : { body: { data: metricItem({ computed_at: '2026-12-03T11:00:00Z' }) } }
    }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  const updated = (slot) => app.$(`[data-slot="${slot}"] span[title]`)?.getAttribute('title') ?? ''
  const drafts = updated('metric:articles:drafts')
  for (let waited = 0; polls < 1 && waited < 7000; waited += 20) await sleep(20)
  await sleep(100)
  const icon = app.$('[data-slot="metric:articles:awaiting"] [data-status="stale"]')
  assert.ok(icon, 'the failed first poll shows its icon over the strip value')
  assert.match(icon.getAttribute('title'), /trace-poll-1/)
  assert.match(app.$('[data-slot="metric:articles:awaiting"]').textContent, /3/)
  for (let waited = 0; polls < 2 && waited < 12000; waited += 20) await sleep(20)
  await sleep(100)
  assert.ok(app.$('[data-slot="metric:articles:awaiting"] [data-status="stale"]') === null, 'the next poll cleared it')
  const awaiting = updated('metric:articles:awaiting')
  assert.match(awaiting, /^Updated/)
  assert.notEqual(awaiting, updated('metric:articles:drafts'), 'each metric has its own time')
  assert.equal(updated('metric:articles:drafts'), drafts, 'the other metric\'s time did not move')
  assert.equal(peek(app, ['metrics', 'articles']).data.find((item) => item.metric === 'awaiting').computed_at, '2026-12-03T11:00:00Z', 'the poll landed in the strip entry')
})

test('unstacked bars stand side by side, area charts draw the comparison, and a repeated tone is patterned', async () => {
  const grouped = chartData({ chart: 'bar', stacked: false, series: [{ key: 'a', label: 'A', values: [3, 5, 4], tone: null }, { key: 'b', label: 'B', values: [2, 1, 6], tone: null }] })
  const stacked = { ...grouped, stacked: true }
  const area = chartData({ chart: 'area', compare: { label: 'previous', values: [1, 2, 3], value: null, change: null } })
  const toned = chartData({ series: [{ key: 'a', label: 'Paid', values: [1, 2, 3], tone: 'positive' }, { key: 'b', label: 'Shipped', values: [2, 3, 4], tone: 'positive' }] })
  const schema = withDashboard(m10Manifest(), ['g', 's', 'a', 't'].map((id) => widgetSlot(id, 'chart')))
  const datas = { g: grouped, s: stacked, a: area, t: toned }
  const app = await mount('/', schema, (method, path) => {
    const id = /^\/widgets\/(\w)/.exec(path)?.[1]
    return id && datas[id] ? { body: { data: widgetItem(id, datas[id]) } } : incidental(method, path)
  })
  const bars = (id) => app.$$(`[data-slot="${id}"] svg.ts-chart rect, [data-slot="${id}"] svg.ts-chart path`).filter((node) => /url\(|var\(--chart/.test(node.getAttribute('fill') ?? ''))
  const xs = (id) => bars(id).map((node) => node.getAttribute('x') ?? node.getAttribute('d')?.slice(0, 12))
  assert.equal(bars('g').length, 6)
  assert.equal(new Set(xs('g')).size, 6, 'grouped bars each have their own position')
  assert.ok(new Set(xs('s')).size < 6, 'stacked bars share a position per category')
  assert.ok(app.$('[data-slot="a"] svg.ts-chart path[stroke-dasharray]'), 'the area chart draws the dashed comparison')
  const swatches = app.$$('[data-slot="t"] [role=group][aria-label=Series] button svg').map((svg) => Boolean(svg.dataset.patterned))
  assert.deepEqual(swatches, [false, true], 'the second series with the same tone is patterned')
  assert.ok(app.$('[data-slot="t"] svg.ts-chart path[stroke-dasharray]'), 'and dashed in the plot')
})

test('the list preload and the page share one request, home links included', async () => {
  const schema = m12Manifest({ home: '?view=unpaid' })
  const app = await mount('/', schema, (method, path) => (path.startsWith('/resources/articles?') ? page([{ id: 1, title: 'Hello' }]) : incidental(method, path)))
  go(app, 'Articles')
  await sleep(300)
  const rows = app.calls.filter((call) => /^\/resources\/articles\?/.test(call.path))
  assert.equal(rows.length, 1, rows.map((call) => call.path).join(' | '))
  assert.match(rows[0].path, /view=unpaid/)
  assert.match(rows[0].path, /count=false/)
  assert.match(rows[0].path, /fields=/)
})

test('one write with a six-metric strip makes one strip request and no card requests', async () => {
  const schema = m10Manifest()
  const names = ['a', 'b', 'c', 'd', 'e', 'f']
  schema.resources[0].metrics = names.map((name) => metricSummary({ name, label: name }))
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') return { status: 204, body: '' }
    if (path === '/metrics/articles') return { body: { data: names.map((name) => metricItem({ name, label: name })) } }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const strips = () => app.calls.filter((call) => call.path === '/metrics/articles').length
  // (An earlier test's timers can still reach this window's fetch: count only this strip's cards.)
  const cards = () => app.calls.filter((call) => names.some((name) => call.path.split('?')[0] === `/metrics/articles/${name}`)).length
  assert.equal(strips(), 1)
  await deleteFirstRow(app)
  await sleep(100)
  assert.equal(strips(), 2, 'one strip refetch')
  assert.equal(cards(), 0, 'no card refetches on their own')
})

test('metric replies order at full precision, and a poll that landed before the first strip keeps its newer value', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary()]
  let strip = []
  let card = null
  const app = await mount('/', schema, (method, path) => {
    if (path === '/metrics/articles') return { body: { data: strip } }
    if (path.startsWith('/metrics/articles/awaiting')) return { body: { data: card } }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const value = () => cache.peek(['metrics', 'articles']).data.find((item) => item.metric === 'awaiting')?.data.value
  // The poll lands before the strip has any entry, and was computed later.
  card = metricItem({ value: 7, computed_at: '2026-12-03T10:00:09Z' })
  await cache.load(['metric', 'articles', 'awaiting', ''], '/metrics/articles/awaiting')
  strip = [metricItem({ value: 4, computed_at: '2026-12-03T10:00:05Z' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  assert.equal(value(), 7, 'the first strip reply never replaces a newer poll')
  // Within one millisecond: microseconds decide.
  strip = [metricItem({ value: 1, computed_at: '2026-12-03T10:00:20.123456Z' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  assert.equal(value(), 1)
  card = metricItem({ value: 2, computed_at: '2026-12-03T10:00:20.123457Z' })
  await cache.load(['metric', 'articles', 'awaiting', ''], '/metrics/articles/awaiting')
  assert.equal(value(), 2, 'one microsecond later wins')
  card = metricItem({ value: 3, computed_at: '2026-12-03T10:00:20.1234565Z' })
  await cache.load(['metric', 'articles', 'awaiting', ''], '/metrics/articles/awaiting')
  assert.equal(value(), 2, 'half a microsecond earlier never wins')
})

test('Undo on a record page restores its own deletion and opens it only after a current, completed restore', async () => {
  for (const variant of ['completed', 'stale', 'pending']) {
    const app = await mount('/resources/articles/records/1', withTrash(m9Manifest()), (method, path) => {
      if (shellRead(method, path)) return incidental(method, path)
      if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
      if (method === 'POST') {
        return variant === 'pending'
          ? { status: 202, body: awaiting('ap-1', { expires_at: new Date(Date.now() + 3_600_000).toISOString() }) }
          : { body: completed({ message: 'Restored 1 record.' }), delay: 200 }
      }
      if (path === '/resources/articles/records/1') return recordReply()
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    await trashFromRecord(app)
    await sleep(150)
    assert.equal(app.dom.window.location.pathname, '/admin/resources/articles')
    app.button('Undo').click()
    await sleep(20)
    if (variant === 'stale') cacheApi(app).setSession('another-session')
    await sleep(350)
    const restore = app.writes().find((write) => write.path === '/resources/articles/actions/@restore')
    assert.equal(restore.body.if_trashed_at, TRASHED_AT, variant)
    assert.equal(
      app.dom.window.location.pathname,
      variant === 'completed' ? '/admin/resources/articles/records/1' : '/admin/resources/articles',
      `${variant}: ${variant === 'completed' ? 'opens the restored record' : 'stays where it is'}`,
    )
  }
})

test('a purge ends a detail page still reading its record, with no request', async () => {
  const app = await mount('/resources/articles/records/1', withTrash(m9Manifest()), (method, path) =>
    path === '/resources/articles/records/1' ? { ...recordReply(), delay: 400 } : incidental(method, path), { settle: 0 })
  const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith('/resources/articles/records/1')).length
  await until(() => reads() > 0)
  await sleep(50)
  const before = reads()
  cacheApi(app).afterWrite('articles', { ids: ['1'], trash: true })
  await sleep(700)
  assert.ok(app.$('main [data-pending]') === null, 'the placeholder is gone')
  assert.match(app.$('main').textContent, /Could not load this record/)
  assert.match(app.$('main').textContent, /deleted permanently/)
  assert.equal(reads(), before, 'and nothing was asked')
})

test('the record page renders its field links', async () => {
  const app = await mount('/resources/articles/records/7', linkManifest(), (method, path) =>
    path === '/resources/articles/records/7' ? { body: { data: linkedRows[0], version: '1', links: { 7: fieldLinks }, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const anchor = (text) => app.$$('main dd a').find((link) => link.textContent === text)
  assert.equal(anchor('shop')?.getAttribute('target'), '_blank')
  assert.equal(anchor('shop').getAttribute('rel'), 'noopener noreferrer')
  assert.equal(anchor('A-7')?.getAttribute('href'), '/admin/resources/articles/records/9')
  assert.equal(anchor('guide')?.getAttribute('href'), '/horizon')
  assert.equal(anchor('plain'), undefined)
})

test('the Markdown fixture renders on the detail page, inert, and each limit falls back to text', async () => {
  const cases = markdownCases()
  const app = await mount('/resources/articles/records/1', manifest({ fields: markdownFields(cases) }), (method, path) => (path.startsWith('/resources/articles/records/1') ? { body: { data: markdownRecord(cases), version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)))
  cases.forEach((entry, index) => {
    const term = app.$$('dt').find((dt) => dt.textContent === `md${index}`)
    assertRendered(term?.nextElementSibling, entry, index)
  })
})

test('the detail page: tab order, ?tab= values, the details blocks, and each display', async () => {
  const schema = tabbed()
  const resource = schema.resources[0]
  resource.fields.push(
    { ...shapes.labels, 'x-admin': { ...shapes.labels['x-admin'], tab: 'main' } },
    { ...shapes.attributes, 'x-admin': { ...shapes.attributes['x-admin'], tab: 'more' } },
    { ...shapes.seo, 'x-admin': { ...shapes.seo['x-admin'], tab: 'main' } },
    field('body', { type: 'string' }, { tab: 'main', kind: 'text', display: { type: 'markdown' } }),
    field('featured_since', { type: ['string', 'null'], format: 'date-time' }, { tab: 'main', toggle: true }),
  )
  resource.related = [
    relatedList({ key: 'latest.articles.id', kind: 'latest', resource: 'articles', field: 'id', label: 'Latest article', columns: null, query_template: 'filter[id][eq]={key}&sort=-id&per_page=1' }),
    relatedList({ key: 'comments', kind: 'has_many', resource: 'articles', field: 'id', label: 'Comments', columns: null }),
  ]
  const record = {
    id: 1, name: 'Lamp', gift: false, gift_message: 'stale', cost: 1, active: true, featured_since: null,
    variants: [{ sku: 'A', color: 'red' }, { sku: 'B', color: null }],
    labels: Array.from({ length: 10 }, (_, index) => `t${index}`),
    attributes: { zeta: '1', alpha: '2' },
    seo: { title: 'Lamps', keywords: ['a', 'b'] },
    body: `# Heading\n\n${'Long line of text. '.repeat(40)}`,
  }
  const reply = (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : path.startsWith('/audit') ? { body: { data: [], next_cursor: null, actors: NO_ACTORS } } : { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  const app = await mount('/resources/articles/records/1', schema, reply)
  assert.deepEqual(app.$$('[role=tablist][aria-label=Sections] [role=tab]').map((tab) => tab.textContent), ['Details', 'More', 'Comments', 'Activity'])
  const terms = () => app.$$('dt').map((dt) => dt.textContent)
  assert.ok(!terms().includes('gift_message'), 'a false condition hides the field')
  assert.ok(!terms().includes('variants'), 'the second tab is its own tab')
  assert.ok(terms().includes('active'), 'the aside')
  const order = app.$$('main dl, main [data-latest]').map((element) => (element.matches('[data-latest]') ? 'latest' : 'fields'))
  assert.equal(order.at(-1), 'latest', 'the field panels come before the latest panels')
  const dd = (name) => app.$$('dt').find((dt) => dt.textContent === name).nextElementSibling
  assert.equal(dd('labels').querySelectorAll('[data-chip]').length, 10, 'chips wrap on the detail page')
  assert.deepEqual([...dd('seo').querySelectorAll('dt')].map((dt) => dt.textContent), ['Title', 'Keywords'])
  assert.match(dd('seo').textContent, /a, b/)
  assert.equal(dd('body').querySelector('.md h1').textContent, 'Heading')
  assert.ok(app.button('Show more'), 'long Markdown is clamped')
  assert.equal(dd('featured_since').textContent, 'No')
  // A collapsed panel starts closed on the detail page too.
  assert.equal(dd('cost').closest('details')?.open, false, 'a collapsed panel')
  assert.match(dd('cost').closest('details').querySelector('summary').textContent, /Internal/)
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'More'))
  assert.match(app.dom.window.location.search, /tab=field%3Amore|tab=field:more/)
  assert.deepEqual([...dd('variants').querySelectorAll('th')].map((th) => th.textContent), ['SKU', 'Color'])
  assert.deepEqual([...dd('attributes').querySelectorAll('dt')].map((dt) => dt.textContent), ['alpha', 'zeta'], 'key-value sorted by key')
  assert.ok(terms().includes('active'), 'the aside shows on a field tab too')
})

test('pages appear in the sidebar under their group and in ⌘K', async () => {
  const app = await mount('/', m17PageSchema(), m17PageApi())
  const link = app.$$('nav a').find((anchor) => anchor.textContent === 'Operations')
  assert.ok(link, 'the sidebar lists the page')
  assert.equal(link.getAttribute('href'), '/admin/pages/ops')
  const shop = app.$$('nav a').map((anchor) => anchor.textContent)
  assert.ok(shop.indexOf('Articles') < shop.indexOf('Operations'), 'after the group\'s resources')
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  assert.ok(app.$$('[role=option]').some((option) => option.textContent.includes('Operations')))
})

test('a record section the manifest leaves out (no record for this person) shows nothing and is never read', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Board()]), m17PageApi())
  assert.equal(app.$('h1').textContent, 'Operations')
  assert.ok(app.$('[data-slot=health]'), 'the board still shows')
  assert.ok(!app.fieldInput('shop_name'), 'no section form')
  assert.ok(!app.calls.some((call) => call.path.startsWith('/pages/ops/sections/')), 'no section read')
})

test('the page renders its board and its record section through the page routes; an unknown page is not found', async () => {
  const app = await mount('/pages/ops', m17PageSchema(), m17PageApi())
  assert.equal(app.$('h1').textContent, 'Operations')
  assert.ok(app.$('[data-slot=health]'), 'the board item\'s slot')
  assert.ok(app.button('Import feed'), 'the header action')
  assert.equal(app.fieldInput('shop_name').value, 'Mugs')
  assert.deepEqual(app.calls.map((call) => call.path).filter((path) => path !== '/schema' && path !== '/badges' && !path.startsWith('/inbox') && !path.startsWith('/approvals')).sort(), ['/pages/ops/items/health', '/pages/ops/sections/settings'])
  const missing = await mount('/pages/nope', m17PageSchema(), m17PageApi())
  assert.match(missing.dom.window.document.body.textContent, /Page not found/)
})

test('a section without abilities.update, or whose reply isn\'t editable, is read-only', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Section({ abilities: { update: false } })]), m17PageApi())
  assert.ok(app.fieldInput('shop_name').disabled)
  assert.equal(app.button('Save changes'), undefined, 'no submit bar')
  const second = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ section: () => ({ body: m17Settings({ editable: false }) }) }))
  assert.ok(second.fieldInput('shop_name').disabled)
})

test('a 404 section shows "unavailable" in its box while the next block renders', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Section(), m17Board()]), m17PageApi({ section: () => ({ status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }) }))
  assert.match(app.$('[data-section=settings]').textContent, /This section isn't available/)
  assert.ok(app.$('[data-slot=health]'), 'the board after it renders')
})

test('a section saved or refused while the panel changed says so, also when the section went', async () => {
  for (const gone of [false, true]) {
    for (const [reply, says] of [[{ body: m17Saved() }, /Changes saved/], [{ status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }, /Not now\./]]) {
      let hidden = false
      const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({
        patch: () => ({ delay: 250, ...reply }),
        section: () => (hidden ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : { body: m17Settings() }),
      }))
      await app.type(app.fieldInput('shop_name'), 'Cups')
      void app.submit()
      await waitFor(() => app.writes().length)
      hidden = gone
      app.dom.window.__backroomCache.setRevision('"other"')
      await waitFor(() => toastTexts(app).some((text) => says.test(text)))
    }
  }
})

test('a second section save sends the first reply\'s version, and nothing goes to /resources', async () => {
  let saves = 0
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ patch: (body) => ({ body: m17Saved({ data: { shop_name: body.shop_name ?? 'Mugs', note: body.note ?? '' }, version: `s${++saves + 1}` }) }) }))
  await app.type(app.fieldInput('shop_name'), 'Cups')
  await app.submit()
  await sleep(100)
  await app.type(app.fieldInput('note'), 'Closed Monday')
  await app.submit()
  await sleep(100)
  const patches = app.calls.filter((call) => call.method === 'PATCH')
  assert.deepEqual(patches.map((call) => call.path), ['/pages/ops/sections/settings', '/pages/ops/sections/settings'])
  assert.deepEqual(patches.map((call) => call.body), [{ shop_name: 'Cups' }, { note: 'Closed Monday' }])
  assert.deepEqual(app.preconditions, ['"s1"', '"s2"'])
  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/settings')).length, 0)
})

test('a 409 reloads the section through its own route', async () => {
  let version = 's1'
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({
    section: () => ({ body: m17Settings({ version, data: { shop_name: version === 's1' ? 'Mugs' : 'Theirs', note: '' } }) }),
    patch: () => {
      version = 's9'
      return { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
    },
  }))
  await app.type(app.fieldInput('shop_name'), 'Mine')
  await app.submit()
  await sleep(200)
  assert.equal(app.fieldInput('shop_name').value, 'Theirs')
  assert.match(app.$('[data-section=settings]').textContent, /changed since you opened it/)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/resources/')).length, 0)
})

test('a write to the resource refetches a mounted section; a section save invalidates its own resource once and no other', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ patch: () => ({ body: m17Saved({ version: 's2' }) }) }))
  const cache = app.dom.window.__backroomCache
  const sectionReads = () => app.calls.filter((call) => call.method === 'GET' && call.path === '/pages/ops/sections/settings').length
  assert.equal(sectionReads(), 1)
  cache.afterWrite('settings')
  await sleep(100)
  assert.equal(sectionReads(), 2, 'an ordinary write of the resource refetches the section')
  cache.afterWrite('articles')
  await sleep(100)
  assert.equal(sectionReads(), 2, 'another resource\'s write doesn\'t')
  await cache.load(['list', 'articles', ''], '/resources/articles')
  cache.mount(['list', 'articles', ''], '/resources/articles')
  const listReads = () => app.calls.filter((call) => call.path === '/resources/articles').length
  const before = listReads()
  await app.type(app.fieldInput('shop_name'), 'Cups')
  await app.submit()
  await sleep(150)
  assert.equal(sectionReads(), 3, 'the save refreshed its own resource once')
  assert.equal(listReads(), before, 'and no other resource')
})

test('the no-data reply revokes the section, clears its row and shows it unavailable', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ patch: () => ({ body: { saved: true, id: null, data: null } }) }))
  const cache = app.dom.window.__backroomCache
  await app.type(app.fieldInput('shop_name'), 'Away')
  await app.submit()
  await sleep(150)
  assert.match(app.$('[data-section=settings]').textContent, /This section isn't available/)
  assert.ok(cache.isRevoked('section:ops:settings'))
  assert.equal(cache.peek(['section', 'settings', 'ops', 'settings']), null)
  assert.doesNotMatch(cache.dump(), /Away/)
})

test('record and widget ids with ":" get distinct identities', async () => {
  const app = await mount('/', m17WidgetSchema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: m17Widget(), __unchecked: path === '/first' || path === '/second' /* cache paths of this test, not API routes */ }))
  const cache = app.dom.window.__backroomCache
  const first = ['rwidget', 'articles', 'a:b', 'c', '']
  const second = ['rwidget', 'articles', 'a', 'b:c', '']
  await cache.load(first, '/first')
  await cache.load(second, '/second')
  cache.revoke('rwidget:articles:a%3Ab:c', { revalidate: false })
  assert.equal(cache.peek(first), null)
  assert.ok(cache.peek(second), 'the other id pair keeps its entry')
})

test('the page route and the record widget strip paint placeholders in pending regions, in the boxes the data fills', async () => {
  const slow = { body: { data: [] }, delay: 1000 }
  const page = await mount('/pages/ops', m17PageSchema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/pages/') ? { ...m17PageApi()(method, path), delay: 1000 } : slow), { settle: 0 })
  for (let waited = 0; !page.$('[data-section=settings] .skeleton') && waited < 800; waited += 5) await sleep(5)
  for (const scope of ['[data-slot=health]', '[data-section=settings]']) {
    const skeletons = page.$$(`${scope} .skeleton`)
    assert.ok(skeletons.length > 0, `placeholders in ${scope}`)
    assert.ok(skeletons.every((skeleton) => skeleton.closest('[data-pending]')), scope)
  }
  assert.ok(page.$('[data-section=settings] [data-pending] [data-sizer] form'), 'the section placeholder is sized by its own form (the inline schema)')

  const record = await mount('/resources/articles/records/1', m17WidgetSchema(), m17WidgetApi(() => ({ body: m17Widget(), delay: 1000 })), { settle: 0 })
  for (let waited = 0; !record.$('[data-slot=sales] .skeleton') && waited < 1000; waited += 5) await sleep(5)
  const strip = record.$$('[data-slot=sales] .skeleton')
  assert.ok(strip.length > 0, 'the strip reserves its slot before the widget arrives')
  assert.ok(strip.every((skeleton) => skeleton.closest('[data-pending]')))
})

// ── Sections with layouts ───────────────────────────────────────────────────────────────────────

const m17PanelSection = () => m17Section({
  fields: [field('shop_name', { type: 'string' }), field('note', { type: 'string' }, { panel: 'Notes' })],
  layout: { tabs: [], panels: [{ name: 'Notes', tab: null, columns: 2, aside: false, collapsed: true, description: null }], wide: false },
})

test('a loading section with a layout reserves the box of its own form', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17PanelSection()]), (method, path) => ({ ...m17PageApi()(method, path), delay: 1000 }), { settle: 0 })
  for (let waited = 0; !app.$('[data-section=settings] [data-pending="shown"]') && waited < 900; waited += 5) await sleep(5)
  const sizer = app.$('[data-section=settings] [data-pending] [data-sizer]')
  assert.ok(sizer, 'an invisible copy of the form sizes the placeholder')
  assert.ok(sizer.hasAttribute('inert') && sizer.getAttribute('aria-hidden') === 'true')
  assert.deepEqual([...sizer.querySelectorAll('[data-field]')].map((node) => node.dataset.field), ['shop_name', 'note'], 'the same fields, in the same grid')
  assert.ok(app.$('[data-section=settings] [data-pending] .skeleton'), 'a skeleton covers it')
  await sleep(1100)
  assert.ok(app.$('[data-section=settings] [data-sizer]') === null, 'the loaded form replaces it')
  assert.equal(app.fieldInput('shop_name').value, 'Mugs')
})

// ── Pages and sections: regressions ─────────────────────────────────────────────────────────────

const m17NotFound = () => ({ status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } })

test('a 404 from a section save, or from its conflict reload, revokes the section, clears its row and shows it unavailable', async () => {
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ patch: m17NotFound }))
  const cache = app.dom.window.__backroomCache
  await app.type(app.fieldInput('shop_name'), 'Away')
  await app.submit()
  await sleep(150)
  assert.match(app.$('[data-section=settings]').textContent, /This section isn't available/, 'the PATCH 404')
  assert.ok(cache.isRevoked('section:ops:settings'))
  assert.equal(cache.peek(['section', 'settings', 'ops', 'settings']), null)
  assert.doesNotMatch(cache.dump(), /Mugs/)

  let gone = false
  const second = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({
    section: () => (gone ? m17NotFound() : { body: m17Settings() }),
    patch: () => {
      gone = true
      return { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
    },
  }))
  const secondCache = second.dom.window.__backroomCache
  await second.type(second.fieldInput('shop_name'), 'Mine')
  await second.submit()
  await sleep(200)
  assert.match(second.$('[data-section=settings]').textContent, /This section isn't available/, 'the conflict reload\'s 404')
  assert.ok(secondCache.isRevoked('section:ops:settings'))
  assert.equal(secondCache.peek(['section', 'settings', 'ops', 'settings']), null)
  assert.doesNotMatch(secondCache.dump(), /Mugs/)
})

test('edit authority comes from the latest read: a refresh that says editable: false makes the form read-only', async () => {
  let editable = true
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({ section: () => ({ body: m17Settings({ editable }) }) }))
  const cache = app.dom.window.__backroomCache
  assert.equal(app.fieldInput('shop_name').disabled, false)
  editable = false
  cache.afterWrite('settings')
  await sleep(150)
  assert.ok(app.fieldInput('shop_name').disabled, 'the refreshed read is read-only')
  assert.equal(app.button('Save changes'), undefined, 'no submit bar')
})

test('a catalog slower than 1.5 s, or a failed one, leaves the page in English', async () => {
  const warned = []
  const original = console.warn
  console.warn = (...args) => warned.push(args.join(' '))
  try {
    const slow = await mount('/resources/articles', m10Manifest(), (method, path) => {
      if (shellRead(method, path)) return incidental(method, path)
      if (path === '/admin/lang/ru.test.json') return { body: ruCatalog(), delay: 3000 }
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    // Settled past the catalog's arrival at 3 s: the late catalog is ignored for this page load.
    }, { bootstrap: ruBootstrap, settle: 3300 })
    assert.match(slow.$('main').textContent, /New article/)
    assert.equal(slow.dom.window.document.documentElement.lang, 'en')
    assert.equal(slow.dom.window.__backroomI18n.activeLocale(), 'en')
    assert.equal(slow.dom.window.__backroomI18n.formatters().locale, 'en')
    assert.equal(warned.filter((line) => line.includes('language catalog')).length, 1)
    const failed = await mount('/resources/articles', m10Manifest(), (method, path) => {
      if (shellRead(method, path)) return incidental(method, path)
      if (path === '/admin/lang/ru.test.json') return { status: 500, body: '' }
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    }, { bootstrap: ruBootstrap })
    assert.match(failed.$('main').textContent, /New article/)
  } finally {
    console.warn = original
  }
})
const filterBar = (app) => app.$('[data-board-filters]')
const filterSelect = (app, label) => filterBar(app).querySelector(`select[aria-label="${label}"]`)

test('the filter bar paints with the board; a filtered URL loads each item once, with only its own filters', async () => {
  const app = await mount('/?filter[status]=paid,refunded&filter[period]=7d', m19bSchema(), m19bApi())
  const bar = filterBar(app)
  assert.equal(bar.getAttribute('role'), 'group')
  assert.match(bar.className, /\bh-9\b/, 'one fixed control row')
  assert.match(bar.className, /overflow-x-auto/, 'it scrolls sideways rather than wrapping')
  assert.equal(filterSelect(app, 'Period').value, '7d')
  assert.match(bar.textContent, /Status: Paid, Refunded/)
  assert.deepEqual(widgetCalls(app).sort(), ['/widgets/activity', '/widgets/pulse', '/widgets/revenue?filter[period]=7d', '/widgets/rows?filter[status]=paid,refunded'])
  assert.equal(app.dom.window.location.search, '?filter[status]=paid,refunded&filter[period]=7d', 'a valid URL stays as it is')
})

test('values the manifest refuses are dropped and the URL is replaced without them; other parameters stay', async () => {
  const app = await mount('/?page=2&filter[status]=refunded,paid,refunded&filter[nope]=1&filter[period]=30d&filter[channel]=web,app', m19bSchema(), m19bApi())
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?page=2&filter[status]=paid,refunded', 'option order, no default, no unknown or refused value')
  assert.ok(widgetCalls(app).includes('/widgets/rows?filter[status]=paid,refunded'))
  assert.ok(widgetCalls(app).includes('/widgets/activity'), 'a refused single value is the default')
  assert.ok(!widgetCalls(app).some((path) => path.includes('nope') || path.includes('channel')))
  const reversed = await mount('/?filter[period]=2026-11-30..2026-11-01', m19bSchema(), m19bApi())
  await sleep(50)
  assert.equal(reversed.dom.window.location.search, '', 'a reversed range is dropped')
  assert.deepEqual(widgetCalls(reversed).filter((path) => path.startsWith('/widgets/revenue')), ['/widgets/revenue'])
})

test('a filter change pushes a history entry and refetches only the items that read it; Reset keeps its space', async () => {
  const app = await mount('/', m19bSchema(), m19bApi())
  const reset = app.button('Reset')
  assert.ok(reset, 'Reset is in the first paint')
  assert.match(reset.className, /\binvisible\b/, 'reserved while every filter is at its default')
  const before = widgetCalls(app).length
  const depth = app.dom.window.history.length
  await m19bChoose(app, filterSelect(app, 'Period'), '7d')
  assert.equal(app.dom.window.location.search, '?filter[period]=7d')
  assert.equal(app.dom.window.history.length, depth + 1)
  assert.deepEqual(widgetCalls(app).slice(before), ['/widgets/revenue?filter[period]=7d'], 'only the item that reads the period')
  assert.doesNotMatch(app.button('Reset').className, /\binvisible\b/)
  await m19bChoose(app, filterSelect(app, 'Period'), '30d')
  assert.equal(app.dom.window.location.search, '', 'the default leaves the URL')
  await m19bChoose(app, filterSelect(app, 'Channel'), '')
  assert.equal(app.dom.window.location.search, '', '"All" is a select\'s default here')
  await m19bChoose(app, filterSelect(app, 'Period'), '')
  assert.equal(app.dom.window.location.search, '?filter[period]=', 'clearing a default is an empty value')
  assert.ok(widgetCalls(app).includes('/widgets/revenue?filter[period]='))
  await app.click(app.button('Reset'))
  await sleep(50)
  assert.equal(app.dom.window.location.search, '')
  assert.match(app.button('Reset').className, /\binvisible\b/)
})

test('a multiple select opens a checkbox popover whose checks apply at once, in one history entry per visit, in a fixed-width button', async () => {
  const app = await mount('/', m19bSchema(), m19bApi())
  const trigger = app.$$('[data-board-filters] button').find((button) => button.textContent.startsWith('Status'))
  assert.match(trigger.className, /\bw-48\b/)
  assert.match(trigger.textContent, /Status: All/)
  const depth = app.dom.window.history.length
  await app.click(trigger)
  const dialog = app.$('[role=dialog][aria-label="Status"]')
  assert.ok(dialog && !filterBar(app).contains(dialog), 'portalled out of the bar')
  const box = (label) => [...app.$('[role=dialog][aria-label="Status"]').querySelectorAll('label')].find((row) => row.textContent === label).querySelector('input')
  const before = widgetCalls(app).length
  box('Refunded').click()
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?filter[status]=refunded', 'a check applies at once')
  assert.equal(app.dom.window.history.length, depth + 1, 'the first change pushes an entry')
  box('Paid').click()
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?filter[status]=paid,refunded', 'in option order')
  assert.equal(app.dom.window.history.length, depth + 1, 'the next ones rewrite it')
  assert.ok(app.$('[role=dialog][aria-label="Status"]'), 'the popover stays open while picking')
  assert.ok(box('Paid').checked && box('Refunded').checked)
  assert.deepEqual(widgetCalls(app).slice(before), ['/widgets/rows?filter[status]=refunded', '/widgets/rows?filter[status]=paid,refunded'], 'the cards follow each check')
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(100)
  assert.ok(app.$('[role=dialog][aria-label="Status"]') === null)
  assert.equal(app.dom.window.location.search, '?filter[status]=paid,refunded', 'closing keeps what applied')
  const button = app.$$('[data-board-filters] button').find((candidate) => candidate.textContent.startsWith('Status'))
  assert.match(button.textContent, /Status: Paid, Refunded2/, 'the names, truncated, and their count')
  // A new visit pushes its own entry.
  await app.click(button)
  box('Pending').click()
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?filter[status]=pending,paid,refunded')
  assert.equal(app.dom.window.history.length, depth + 2)
})

test('"Custom…" opens two dates that apply as an explicit range when the popover closes', async () => {
  const app = await mount('/', m19bSchema(), m19bApi())
  await m19bChoose(app, filterSelect(app, 'Period'), '\u0000custom')
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog, 'the custom range popover')
  assert.equal(app.dom.window.location.search, '', 'choosing Custom… alone changes nothing')
  const [from, to] = dialog.querySelectorAll('input[type=date]')
  await app.type(from, '2026-11-30')
  await app.type(to, '2026-11-01')
  assert.match(dialog.textContent, /Choose 1 to 730 days/, 'a reversed range says why it can\'t apply')
  await app.type(to, '2026-12-02')
  await app.click([...dialog.querySelectorAll('button')].find((button) => button.textContent === 'Apply'))
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?filter[period]=2026-11-30..2026-12-02')
  assert.ok(widgetCalls(app).includes('/widgets/revenue?filter[period]=2026-11-30..2026-12-02'))
  const select = filterSelect(app, 'Period')
  assert.equal(select.value, '2026-11-30..2026-12-02')
  assert.match(select.selectedOptions[0].textContent, /Nov/, 'the option reads as dates')
})

test('a stats card is full width, sized by its capacity, with no heading; empty cells stay empty', async () => {
  const app = await mount('/', m19bSchema(), m19bApi({ pulse: () => ({ body: m19bData.pulse(), delay: 300 }) }), { settle: 50 })
  const slot = app.$('[data-slot=pulse]')
  assert.equal(slot.getAttribute('data-stats'), '5')
  assert.equal(slot.style.getPropertyValue('--stats-wide'), '2')
  assert.equal(slot.style.getPropertyValue('--stats-narrow'), '3')
  assert.equal(slot.getAttribute('aria-label'), 'Shop pulse', 'its title names the region')
  assert.equal(slot.querySelectorAll('[data-shape=value]').length, 5, 'a placeholder per cell of its capacity')
  assert.ok(slot.querySelector('button[data-refresh]'))
  await sleep(400)
  const cells = [...slot.querySelector('.stats-grid').children]
  assert.equal(cells.length, 5)
  // Rows as even as they go: five wide are three and two (no lone cell stretched across the card);
  // two a row narrow, the last one alone.
  assert.deepEqual(cells.map((cell) => cell.style.getPropertyValue('--wide')), ['4', '4', '4', '6', '6'])
  assert.deepEqual(cells.map((cell) => cell.style.getPropertyValue('--narrow')), ['6', '6', '6', '6', '12'])
  assert.deepEqual(cells.slice(0, 3).map((cell) => cell.querySelector('p').textContent), ['Orders today', 'Pending', 'Refunded'])
  assert.equal(cells.slice(3).every((cell) => cell.childElementCount === 0), true, 'fewer entries leave empty cells')
  assert.match(cells[0].textContent, /▲ 20 %/)
  assert.equal(slot.querySelectorAll('button[data-refresh]').length, 1, 'the controls sit in the first cell')
  assert.doesNotMatch(slot.textContent, /Shop pulse/, 'no visible heading')
})

test('a chart\'s header figures replace its total, every chip in sight; its table view captions them', async () => {
  const app = await mount('/', m19bSchema(), m19bApi())
  const slot = app.$('[data-slot=activity]')
  const lane = slot.querySelector('[data-chart-stats]')
  assert.ok(lane)
  // Nothing hides a chip from sight while a screen reader still reads it: no clipped lane, no
  // container query that hides it on a narrow card.
  for (const name of ['hidden', 'overflow-hidden', 'h-6', 'max-w-[50%]', '@sm:flex', '@xs:flex']) assert.ok(!lane.classList.contains(name), `${name}: ${lane.className}`)
  assert.equal(lane.dataset.chartSummary, 'inline', 'beside the title where it fits')
  assert.deepEqual([...lane.children].map((chip) => chip.getAttribute('title')), ['Today: 4', 'This week: 30'])
  assert.match(lane.textContent, /Today 4/, 'a space between the label and the figure')
  assert.match(lane.textContent, /This week 30/)
  assert.ok(lane.querySelector('.text-positive'), 'a toned figure')
  assert.doesNotMatch(slot.querySelector('.\\@container').textContent, /^Activity7/, 'no total beside them')
  await app.click(slot.querySelector('button[aria-pressed]'))
  assert.match(slot.querySelector('caption[data-chart-stats]').textContent, /Today 4 · This week 30/)
})

test('delta cells show ▲ / ▼ and the magnitude, toned by polarity, right-aligned', async () => {
  const app = await mount('/', m19bSchema(), m19bApi())
  const rows = app.$$('[data-slot=rows] tbody tr').map((row) => row.querySelectorAll('td')[1])
  assert.equal(rows[0].textContent, '▲ 4.0')
  assert.ok(rows[0].querySelector('.text-positive'))
  assert.equal(rows[1].textContent, '▼ 2.5')
  assert.ok(rows[1].querySelector('.text-critical'))
  assert.equal(rows[2].textContent, '0.0', 'zero has no arrow')
  assert.ok(rows[2].querySelector('.text-muted-foreground'))
  assert.equal(rows[3].textContent, '—')
  assert.ok(rows.every((cell) => cell.className.includes('text-right')))
  assert.match(app.$$('[data-slot=rows] th')[1].className, /text-right/)
})

test('a date-bound metric has no range select; its subtitle is the period it covers', async () => {
  const bound = { id: 'metric:articles:revenue', kind: 'metric', resource: 'articles', metric: 'revenue', title: 'Revenue', shape: 'value', span: 1, rows: 1, poll: null, ranges: [], range: null, filters: ['period'], cache_secs: null, stats: null }
  const app = await mount('/?filter[period]=2026-11-01..2026-11-30', m19bSchema([bound]), (method, path) => {
    if (path.startsWith('/widgets/metric')) return { body: { data: { id: bound.id, kind: 'metric', title: 'Revenue', resource: 'articles', metric: 'revenue', range: null, ranges: [], period: { start: '2026-11-01', end: '2026-11-30', timezone: 'UTC' }, computed_at: ago(1), data: { kind: 'value', value: 5, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' }, cached: false } } }
    return incidental(method, path)
  })
  const card = app.$('[data-slot="metric:articles:revenue"]')
  assert.ok(card.querySelector('select') === null)
  assert.match(card.querySelector('[data-period]').textContent, /Nov 1\D+30/)
  assert.deepEqual(widgetCalls(app), ['/widgets/metric%3Aarticles%3Arevenue?filter[period]=2026-11-01..2026-11-30'], 'no range parameter')
})

test('a page has one page-wide filter bar, and its item routes carry each item\'s filters', async () => {
  const board = { ...m17Board(), items: [{ ...m17Board().items[0], filters: ['channel'] }] }
  const app = await mount('/pages/ops?filter[channel]=app', m17PageSchema([board, m17Section()], { filters: m19bFilters() }), (method, path) => {
    if (path.startsWith('/pages/ops/items/health')) return { body: m17Item }
    return m17PageApi()(method, path)
  })
  assert.equal(app.$$('[data-board-filters]').length, 1)
  assert.equal(filterSelect(app, 'Channel').value, 'app')
  assert.ok(app.calls.some((call) => call.path === '/pages/ops/items/health?filter[channel]=app'))
  assert.equal(app.calls.filter((call) => call.path.startsWith('/pages/ops/items/health')).length, 1, 'the preload and the page share one request')
})

test('filter labels and option labels are app text the catalog translates', async () => {
  const catalog = () => ({ ...ruCatalog(), app: { ...ruCatalog().app, Status: 'Статус', Paid: 'Оплачен', Period: 'Период' } })
  const app = await mount('/?filter[status]=paid', m19bSchema(), (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog() } : m19bApi()(method, path)), { bootstrap: ruBootstrap })
  assert.match(filterBar(app).textContent, /Статус: Оплачен/)
  assert.ok(filterSelect(app, 'Период'), 'the dates filter\'s label')
})

// --- Dashboard regressions ------------------------------------------------------------------------

test('filters named constructor or __proto__ read and write their own values', async () => {
  const filters = [
    { name: 'constructor', label: 'Kind', kind: 'select', multiple: true, options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }], default: null },
    { name: '__proto__', label: 'Proto', kind: 'select', multiple: false, options: [{ value: 'x', label: 'X' }], default: null },
  ]
  const items = [m19bItem('revenue', { title: 'Revenue', filters: ['constructor', '__proto__'] })]
  const app = await mount('/?filter[__proto__]=x', m19bSchema(items, filters), m19bApi())
  assert.match(filterBar(app).textContent, /Kind: All/, 'no inherited value')
  assert.equal(filterSelect(app, 'Proto').value, 'x')
  assert.deepEqual(widgetCalls(app), ['/widgets/revenue?filter[__proto__]=x'])
  await m19bChoose(app, filterSelect(app, 'Proto'), '')
  assert.equal(app.dom.window.location.search, '')
})

test('a date-bound card reserves its period box from the first frame; the last day can\'t end a range', async () => {
  const bound = { id: 'metric:articles:trend', kind: 'metric', resource: 'articles', metric: 'trend', title: 'Trend', shape: 'chart', span: 2, rows: 2, poll: null, ranges: [], range: null, filters: ['period'], cache_secs: null, stats: null }
  const app = await mount('/', m19bSchema([bound]), (method, path) => {
    if (path.startsWith('/widgets/metric')) {
      return { delay: 300, body: { data: { id: bound.id, kind: 'metric', title: 'Trend', range: null, ranges: [], period: { start: '2026-11-07', end: '2026-12-06', timezone: 'UTC' }, computed_at: ago(1), data: { kind: 'chart', chart: 'line', stacked: false, horizontal: false, x: { type: 'category' }, categories: ['a'], series: [{ key: 's', label: 'S', values: [1], tone: null }], format: fmt.number(), total: null, compare: null }, resource: null, metric: null, cached: false } } }
    }
    return incidental(method, path)
  }, { settle: 50 })
  const box = app.$('[data-slot="metric:articles:trend"] [data-period]')
  assert.ok(box, 'the box is there before the data')
  assert.match(box.className, /\bw-28\b/)
  assert.equal(box.textContent, '')
  await sleep(400)
  assert.match(app.$('[data-slot="metric:articles:trend"] [data-period]').textContent, /Nov 7/)
  const edge = await mount('/?filter[period]=9999-12-30..9999-12-31', m19bSchema(), m19bApi())
  await sleep(50)
  assert.equal(edge.dom.window.location.search, '', 'dropped, as the server would refuse it')
})

test('a key the URL cleanup counts as a filter never survives it; a single select is never split', async () => {
  const app = await mount('/?tab=1&filter%5Bperiod%ZZ%5D=1&filter[channel]=web,web', m19bSchema(), m19bApi())
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?tab=1')
  assert.deepEqual(widgetCalls(app).filter((path) => path.startsWith('/widgets/activity')), ['/widgets/activity'])
})

// --- More dashboard regressions -------------------------------------------------------------------

test('another parameter that isn\'t valid percent-encoding never breaks the filter bar', async () => {
  const app = await mount('/?tab=%E0%A4%A&filter[bad]=1', m19bSchema(), m19bApi())
  await sleep(50)
  assert.ok(filterBar(app), 'the board renders')
  assert.equal(app.dom.window.location.search, '?tab=%E0%A4%A')
  await m19bChoose(app, filterSelect(app, 'Period'), '7d')
  assert.equal(app.dom.window.location.search, '?tab=%E0%A4%A&filter[period]=7d')
})

test('closing an unchanged custom range pushes no history entry', async () => {
  const app = await mount('/?filter[period]=2026-11-01..2026-11-30', m19bSchema(), m19bApi())
  const depth = app.dom.window.history.length
  await m19bChoose(app, filterSelect(app, 'Period'), '\u0000custom')
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(100)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.dom.window.history.length, depth)
  assert.equal(app.dom.window.location.search, '?filter[period]=2026-11-01..2026-11-30')
})

test('the SPA formats every shared bytes and compact case as the server does', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const { formatValue } = app.dom.window.__backroomPresentation
  for (const { value, format, text } of fixture('format-cases.json')) assert.equal(formatValue(value, format), text, `${JSON.stringify(value)} as ${JSON.stringify(format)}`)
})

test('the sort is exact over big integers, decimals and negatives, keeps nulls last and cycles asc, desc, none', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const { sortRows, nextSort } = app.dom.window.__backroomPresentation
  const data = { kind: 'table', columns: [{ key: 'n', label: 'N', cell: { type: 'number', format: fmt.number() } }], rows: [['9007199254740993'], [null], ['-2.5'], ['9007199254740992'], ['-10'], ['0.10'], ['0.1'], [3]], empty_text: null }
  const asc = sortRows(data, { column: 0, descending: false }).map((row) => row[0])
  assert.deepEqual(asc, ['-10', '-2.5', '0.10', '0.1', 3, '9007199254740992', '9007199254740993', null], 'stable for equal values, nulls last')
  const desc = sortRows(data, { column: 0, descending: true }).map((row) => row[0])
  assert.deepEqual(desc, ['9007199254740993', '9007199254740992', 3, '0.10', '0.1', '-2.5', '-10', null], 'nulls stay last')
  assert.deepEqual(sortRows(data, null), data.rows)
  // Exponent notation is expanded, never left incomparable.
  const wide = { ...data, rows: [[1e21], [2], ['2.5e-7'], ['1E+3'], [-1e21], ['0.00000025']] }
  assert.deepEqual(sortRows(wide, { column: 0, descending: false }).map((row) => row[0]), [-1e21, '2.5e-7', '0.00000025', 2, '1E+3', 1e21])
  const first = nextSort(null, 0)
  assert.deepEqual(first, { column: 0, descending: false })
  assert.deepEqual(nextSort(first, 0), { column: 0, descending: true })
  assert.equal(nextSort(nextSort(first, 0), 0), null)
  assert.deepEqual(nextSort(first, 1), { column: 1, descending: false })
})

test('a table item shows its totals footer, sorts by a header, renders links by origin and downloads CSV', async () => {
  const app = await mount('/pages/ops', m27Page([m27Slot('report')]), (method, path) => (path.startsWith('/pages/ops/items/report') ? { body: m27Item('report', m27Table()) } : incidental(method, path)))
  const card = app.$('[data-slot=report]')
  const footer = card.querySelector('tfoot[data-totals]')
  assert.ok(footer, 'the totals footer')
  assert.match(footer.className, /sticky/)
  assert.match(footer.textContent, /Total/)
  assert.match(footer.textContent, /9,007,199,254,741,003\.50/)
  const names = () => [...card.querySelectorAll('tbody tr')].map((row) => row.cells[0].textContent)
  assert.deepEqual(names(), ['Beta', 'Alpha', 'Gamma'])
  const sort = card.querySelector('th button[aria-label="Sort by Amount"]')
  assert.ok(sort)
  await app.click(sort)
  assert.deepEqual(names(), ['Beta', 'Alpha', 'Gamma'], 'ascending: 10.50 < 9007199254740993, null last')
  assert.equal(sort.closest('th').getAttribute('aria-sort'), 'ascending')
  await app.click(sort)
  assert.deepEqual(names(), ['Alpha', 'Beta', 'Gamma'])
  await app.click(card.querySelector('th button[aria-label="Sort by Name"]'))
  assert.deepEqual(names(), ['Alpha', 'Beta', 'Gamma'])
  assert.match(card.querySelector('tfoot').textContent, /9,007,199,254,741,003\.50/, 'the totals stay in the footer')
  const links = Object.fromEntries([...card.querySelectorAll('tbody a')].map((anchor) => [anchor.textContent, anchor]))
  assert.equal(links.Docs.getAttribute('target'), '_blank')
  assert.equal(links.Docs.getAttribute('rel'), 'noopener noreferrer')
  assert.equal(links.Orders.getAttribute('href'), '/admin/resources/articles?q=x')
  assert.equal(links.Orders.getAttribute('target'), null)
  assert.equal(links.Health.getAttribute('href'), 'http://localhost/healthz')
  assert.equal(links.Health.getAttribute('target'), null)
  await app.click(links.Orders)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'an in-panel link navigates in the app')
  const again = await mount('/pages/ops', m27Page([m27Slot('report')]), (method, path) => (path.startsWith('/pages/ops/items/report') ? { body: m27Item('report', m27Table()) } : incidental(method, path)), { bootstrap: { identity: 'id-1' } })
  const csv = again.$('[data-slot=report] a[aria-label="Download CSV"]')
  assert.ok(csv)
  assert.equal(csv.getAttribute('href'), '/admin/api/v2/pages/ops/items/report?format=csv&identity=id-1')
  const plain = await mount('/pages/ops', m27Page([m27Slot('report')]), (method, path) => (path.startsWith('/pages/ops/items/report') ? { body: m27Item('report', m27Table({ export_csv: false, sortable: false, totals: null })) } : incidental(method, path)))
  assert.ok(plain.$('[data-slot=report] a[aria-label="Download CSV"]') === null, 'no button without export_csv')
  assert.ok(plain.$('[data-slot=report] th button') === null, 'no sort buttons without sortable')
  assert.ok(plain.$('[data-slot=report] tfoot') === null)
})

test('a plotted table draws its series on their own axes and formats, with a picker; either half collapses', async () => {
  const table = {
    kind: 'table',
    columns: [
      { key: 'day', label: 'Day', cell: { type: 'date' } },
      { key: 'revenue', label: 'Revenue', cell: { type: 'number', format: { type: 'currency', code: 'EUR', minor_units: false } } },
      { key: 'orders', label: 'Orders', cell: { type: 'number', format: fmt.number() } },
      { key: 'refunds', label: 'Refunds', cell: { type: 'number', format: fmt.number() } },
      { key: 'rate', label: 'Rate', cell: { type: 'number', format: fmt.percent() } },
    ],
    rows: [['2026-12-01', '10.00', 3, 1, '0.5'], [null, '1.00', 1, 0, '0.1'], ['2026-12-02', '12.00', 4, 0, '0.25']],
    chart: { kind: 'bars', x: 'day', series: ['revenue'], right_y: 'rate', stacked: false, picker: ['orders', 'refunds'] }, empty_text: null,
  }
  const app = await mount('/pages/ops', m27Page([m27Slot('sales')]), (method, path) => (path.startsWith('/pages/ops/items/sales') ? { body: m27Item('sales', table) } : incidental(method, path)))
  const { plotData } = app.dom.window.__backroomPresentation
  const chart = plotData(table, table.chart, ['revenue'])
  assert.equal(chart.chart, 'bar')
  assert.deepEqual(chart.x, { type: 'date', bucket: 'day' })
  assert.equal(chart.categories.length, 2, 'a row without an x is left out')
  const right = chart.series.find((series) => series.axis === 'right')
  assert.equal(right.label, 'Rate')
  assert.deepEqual(right.format, fmt.percent())
  assert.deepEqual(chart.series.find((series) => series.label === 'Revenue').format, { type: 'currency', code: 'EUR', minor_units: false })
  assert.deepEqual(chart.format, { type: 'currency', code: 'EUR', minor_units: false })
  assert.deepEqual(plotData(table, table.chart, ['orders']).series.map((series) => series.label), ['Orders', 'Rate'], 'the picker replaces the left series only')
  const card = app.$('[data-slot=sales]')
  const picker = card.querySelector('select[aria-label="Series"]')
  assert.ok(picker, 'the picker')
  assert.deepEqual([...picker.options].map((option) => option.textContent), ['Revenue', 'Orders', 'Refunds'])
  picker.value = 'orders'
  picker.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
  assert.equal(card.querySelector('select[aria-label="Series"]').value, 'orders')
  assert.ok(card.querySelector('table'), 'the rows under the chart')
  const toggle = (view) => card.querySelector(`[data-view-toggle=${view}]`)
  const classes = (element) => element.className.split(/\s+/)
  for (const view of ['chart', 'table']) {
    assert.equal(toggle(view).getAttribute('aria-pressed'), 'true', `${view}: both views show`)
    assert.ok(classes(toggle(view)).includes('bg-muted'))
  }
  await app.click(card.querySelector('button[aria-label="Table for sales"]'))
  assert.ok(card.querySelector('table') === null, 'the table collapses')
  assert.ok(card.querySelector('select[aria-label="Series"]'), 'the chart stays')
  // The view on screen looks active and the hidden one muted, never the other way round.
  assert.equal(toggle('chart').getAttribute('aria-pressed'), 'true')
  assert.ok(classes(toggle('chart')).includes('bg-muted'))
  assert.ok(classes(toggle('chart')).includes('text-foreground'))
  assert.doesNotMatch(toggle('chart').className, /opacity/, 'the last view on screen is never faded')
  assert.equal(toggle('chart').hasAttribute('disabled'), false)
  assert.equal(toggle('chart').getAttribute('aria-disabled'), 'true', 'it can\'t hide the last view')
  assert.equal(toggle('table').getAttribute('aria-pressed'), 'false')
  assert.ok(!classes(toggle('table')).includes('bg-muted'))
  assert.ok(classes(toggle('table')).includes('text-muted-foreground'))
  await app.click(toggle('chart'))
  assert.ok(card.querySelector('select[aria-label="Series"]'), 'a press on the last view does nothing')
  await app.click(card.querySelector('button[aria-label="Show the table"]'))
  await app.click(card.querySelector('button[aria-label="Chart for sales"]'))
  assert.ok(card.querySelector('select[aria-label="Series"]') === null, 'the chart collapses')
  assert.ok(card.querySelector('table'))
})

test('a chart with_table shows its table under the chart, with no toggle', async () => {
  const chart = { kind: 'chart', chart: 'line', stacked: false, horizontal: false, x: { type: 'category' }, categories: ['a', 'b'], series: [{ key: 'hits', label: 'Hits', values: [1, 2], tone: null }], format: fmt.number(), with_table: true, total: null, compare: null }
  const app = await mount('/pages/ops', m27Page([m27Slot('hits', 'chart')]), (method, path) => (path.startsWith('/pages/ops/items/hits') ? { body: m27Item('hits', chart) } : incidental(method, path)))
  const card = app.$('[data-slot=hits]')
  assert.ok(card.querySelector('table'), 'the table')
  assert.ok(card.querySelector('button[aria-label="Table for hits"]') === null, 'no toggle')
  const plain = await mount('/pages/ops', m27Page([m27Slot('hits', 'chart')]), (method, path) => (path.startsWith('/pages/ops/items/hits') ? { body: m27Item('hits', { ...chart, with_table: false }) } : incidental(method, path)))
  assert.ok(plain.$('[data-slot=hits] button[aria-label="Table for hits"]'), 'the toggle without with_table')
})

test('a code entry is escaped, scrollable preformatted text with a copy button', async () => {
  const copied = []
  const data = { kind: 'key_value', entries: [{ label: 'Version', value: '1.2.3', format: null, tone: null }, { label: 'Config', value: '<script>alert(1)</script>\n  indent: 2', code: true, format: null, tone: null }] }
  const app = await mount('/pages/ops', m27Page([m27Slot('build', 'key_value')]), (method, path) => (path.startsWith('/pages/ops/items/build') ? { body: m27Item('build', data) } : incidental(method, path)), {
    before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async (text) => void copied.push(text) }, configurable: true }),
  })
  const pre = app.$('[data-slot=build] [data-code] pre')
  assert.ok(pre)
  assert.equal(pre.textContent, '<script>alert(1)</script>\n  indent: 2')
  assert.ok(pre.querySelector('script') === null, 'escaped')
  assert.match(pre.className, /max-h-64/)
  assert.match(pre.className, /overflow-auto/)
  await app.click(app.$('[data-slot=build] button[aria-label="Copy Config"]'))
  assert.deepEqual(copied, ['<script>alert(1)</script>\n  indent: 2'])
  assert.ok(app.$('[data-slot=build] button[aria-label="Copied"]'))
  // A refused clipboard selects the text instead, ready to copy by hand.
  const refused = await mount('/pages/ops', m27Page([m27Slot('build', 'key_value')]), (method, path) => (path.startsWith('/pages/ops/items/build') ? { body: m27Item('build', data) } : incidental(method, path)), {
    before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async () => { throw new Error('denied') } }, configurable: true }),
  })
  await refused.click(refused.$('[data-slot=build] button[aria-label="Copy Config"]'))
  await sleep(20)
  assert.equal(refused.dom.window.getSelection().toString(), '<script>alert(1)</script>\n  indent: 2')
})

test('a refresh sends the item\'s tag and a 304 keeps the stored reply under the new time', async () => {
  let reads = 0
  const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
    if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
    reads += 1
    return reads === 1
      ? { body: m27Item('report', m27Table()), headers: { etag: 'W/"t1"' } }
      : { status: 304, headers: { etag: 'W/"t1"', 'x-backroom-computed-at': '2026-12-08T10:00:00Z', 'x-backroom-cached': 'false' } }
  })
  assert.match(app.$('[data-slot=report]').textContent, /Beta/)
  await app.click(app.$('[data-slot=report] button[data-refresh]'))
  await sleep(100)
  const sent = app.headers.filter((entry) => entry.path.startsWith('/pages/ops/items/report'))
  assert.equal(sent.length, 2)
  assert.equal(sent[0].headers['If-None-Match'], undefined)
  assert.equal(sent[1].headers['If-None-Match'], 'W/"t1"')
  assert.match(app.$('[data-slot=report]').textContent, /Beta/, 'the stored reply stays')
  assert.ok(app.$('[data-slot=report] [role=alert]') === null)
})

test('an item\'s 304 keeps the stored reply only when it names the stored tag; any other reads once more without it', async () => {
  const fresh = m27Item('report', m27Table({ rows: [['Delta', { label: 'Docs', href: 'https://example.com/docs' }, '1.00']], totals: [null, null, '1.00'] }))
  for (const [validator, kept] of [['W/"t1"', true], ['"t1"', true], ['W/"t2"', false], [null, false], ['t1', false], ['W/t1', false], ['W/"t1"x', false]]) {
    const what = `a 304 with ${JSON.stringify(validator)}`
    let reads = 0
    const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
      if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
      reads += 1
      if (reads === 1) return { body: m27Item('report', m27Table()), headers: { etag: 'W/"t1"' } }
      if (reads === 2) return { status: 304, headers: { ...(validator === null ? {} : { etag: validator }), 'x-backroom-computed-at': '2026-12-08T10:00:00Z', 'x-backroom-cached': 'false' } }
      return { body: fresh, headers: { etag: 'W/"t2"' } }
    })
    assert.match(app.$('[data-slot=report]').textContent, /Beta/)
    await app.click(app.$('[data-slot=report] button[data-refresh]'))
    for (let tries = 0; tries < 40 && !(kept ? reads >= 2 : /Delta/.test(app.$('[data-slot=report]').textContent)); tries++) await sleep(25)
    const sent = app.headers.filter((entry) => entry.path.startsWith('/pages/ops/items/report')).map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, kept ? [undefined, 'W/"t1"'] : [undefined, 'W/"t1"', undefined], `${what}: the reads`)
    assert.match(app.$('[data-slot=report]').textContent, kept ? /Beta/ : /Delta/, `${what}: the reply shown`)
    assert.ok(app.$('[data-slot=report] [role=alert]') === null, `${what}: no error`)
  }
})

test('an item reply whose ETag is malformed is not remembered: its refresh reads without a tag', async () => {
  for (const tag of ['t1', 'W/t1', 'W/"t1"x']) {
    let reads = 0
    const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
      if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
      reads += 1
      return { body: m27Item('report', m27Table()), headers: { etag: tag } }
    })
    await app.click(app.$('[data-slot=report] button[data-refresh]'))
    for (let tries = 0; tries < 40 && reads < 2; tries++) await sleep(25)
    const sent = app.headers.filter((entry) => entry.path.startsWith('/pages/ops/items/report')).map((entry) => entry.headers['If-None-Match'])
    assert.deepEqual(sent, [undefined, undefined], `${tag}: no tag sent back`)
    assert.match(app.$('[data-slot=report]').textContent, /Beta/, `${tag}: the reply shown`)
  }
})

test('an item read again without its tag and answered 304 once more fails, without a third read', async () => {
  let reads = 0
  const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
    if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
    reads += 1
    return reads === 1 ? { body: m27Item('report', m27Table()), headers: { etag: 'W/"t1"' } } : { status: 304, headers: { etag: 'W/"t2"' } }
  })
  await app.click(app.$('[data-slot=report] button[data-refresh]'))
  for (let tries = 0; tries < 40 && reads < 3; tries++) await sleep(25)
  await sleep(100)
  const sent = app.headers.filter((entry) => entry.path.startsWith('/pages/ops/items/report')).map((entry) => entry.headers['If-None-Match'])
  assert.deepEqual(sent, [undefined, 'W/"t1"', undefined], 'one conditional read, one without the tag, no more')
})

test('tabs render under the shared blocks; only the active tab loads; a switch keeps the filters', async () => {
  const schema = m17PageSchema([m17Board()], { actions: [], tabs: m27Tabs() })
  const items = (app) => app.calls.map((call) => call.path).filter((path) => path.startsWith('/pages/ops/items/')).map((path) => path.split('/')[4].split('?')[0])
  const app = await mount('/pages/ops?ref=1', schema, m27TabApi)
  const tabs = app.$$('[role=tablist] [role=tab]')
  assert.deepEqual(tabs.map((tab) => tab.textContent), ['Orders', 'Links'])
  assert.equal(app.$('[role=tablist]').getAttribute('aria-label'), 'Tabs')
  assert.equal(tabs[0].getAttribute('aria-selected'), 'true')
  assert.ok(app.$('[data-slot=health]'), 'the shared block')
  assert.ok(app.$('[role=tabpanel] [data-slot=late]'))
  assert.ok(app.$('[data-slot=broken]') === null)
  assert.deepEqual([...new Set(items(app))].sort(), ['health', 'late'], 'the hidden tab loads nothing')
  const before = app.dom.window.history.length
  await app.click(tabs[1])
  assert.equal(app.dom.window.location.search, '?ref=1&tab=links')
  assert.equal(app.dom.window.history.length, before, 'the URL is replaced')
  assert.ok(app.$('[role=tabpanel] [data-slot=broken]'))
  assert.ok(app.$('[data-slot=late]') === null)
  assert.ok(items(app).includes('broken'))
  const direct = await mount('/pages/ops?tab=links', schema, m27TabApi)
  assert.deepEqual([...new Set(items(direct))].sort(), ['broken', 'health'], 'the preload follows ?tab=')
  const unknown = await mount('/pages/ops?tab=gone', schema, m27TabApi)
  assert.equal(unknown.$('[role=tab][aria-selected=true]').textContent, 'Orders', 'an unknown tab means the first')
})

test('a tab no longer listed falls back to the first, and its items leave the identities', async () => {
  const schema = m17PageSchema([m17Board()], { actions: [], tabs: m27Tabs() })
  const app = await mount('/pages/ops?tab=links', schema, m27TabApi)
  assert.ok(app.$('[data-slot=broken]'))
  const smaller = m17PageSchema([m17Board()], { actions: [], tabs: m27Tabs().slice(0, 1) })
  const again = await mount('/pages/ops?tab=links', smaller, m27TabApi)
  assert.equal(again.$('[role=tab][aria-selected=true]').textContent, 'Orders')
  assert.ok(again.$('[data-slot=late]'))
  assert.ok(again.$('[data-slot=broken]') === null)
})

test('a page badge shows on its link, and a panel with only page badges loads them', async () => {
  const schema = m17PageSchema([m17Board()], { badge: true })
  const app = await mount('/', schema, (method, path) => (path === '/badges' ? { body: { data: {}, pages: { ops: { count: 4, exact: true, tone: 'critical', view: null, label: null } } } } : incidental(method, path)))
  assert.ok(app.calls.some((call) => call.path === '/badges'), 'the badges load')
  const link = app.$$('nav a').find((anchor) => anchor.textContent.startsWith('Operations'))
  const badge = link.querySelector('[data-tone]')
  assert.equal(badge.textContent, '4')
  assert.equal(badge.getAttribute('data-tone'), 'critical')
  const none = await mount('/', m17PageSchema([m17Board()]), incidental)
  assert.equal(none.calls.some((call) => call.path === '/badges'), false, 'no badge, no request')
})

test('a newer request\'s reply wins over an earlier body computed later, so a key masked since never stays', async () => {
  let reads = 0
  const table = (masked) => ({
    kind: 'table',
    columns: [{ key: 'order', label: 'Order', cell: { type: 'record', resource: 'articles' } }],
    rows: [[masked ? null : '7']], empty_text: null,
  })
  const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
    if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
    reads += 1
    // The first read was computed at 10:05; the next (a server cache overwritten by a slower,
    // older computation) at 10:00, projected after the reader lost the record.
    return reads === 1
      ? { body: { data: widgetItem('report', table(false), { computed_at: '2026-12-08T10:05:00Z', records: { articles: { 7: { title: 'Order seven', link: true } } } }) } }
      : { body: { data: widgetItem('report', table(true), { computed_at: '2026-12-08T10:00:00Z' }) } }
  })
  assert.match(app.$('[data-slot=report]').textContent, /Order seven/)
  await app.click(app.$('[data-slot=report] button[data-refresh]'))
  await sleep(100)
  assert.doesNotMatch(app.$('[data-slot=report]').textContent, /Order seven|#7/, 'the masked projection replaces the earlier one')
})

test('a record or field named computed_at is content, so a change to it replaces the stored item', async () => {
  let reads = 0
  const at = '2026-12-05T00:00:00Z'
  const item = (records) => ({ data: { ...widgetItem('t', valueCard(3)).valueOf(), computed_at: at, records } })
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/widgets/t') return { body: reads++ ? item({ articles: { computed_at: { title: null, link: false } } }) : item({ articles: { computed_at: { title: 'Secret', link: true } } }) }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const key = ['item', '', 't', '', '']
  await cache.load(key, '/widgets/t')
  assert.equal(cache.peek(key).data.records.articles.computed_at.title, 'Secret')
  cache.invalidate((other) => other[0] === 'item')
  await cache.load(key, '/widgets/t')
  assert.equal(cache.peek(key).data.records.articles.computed_at.title, null, 'the masked title replaces the old one')
})

test('between a strip and its card\'s own poll, the later request wins, whatever either computed', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts' })]
  let order = 'strip-first'
  const app = await mount('/', schema, (method, path) => {
    const slowStrip = order === 'strip-first'
    if (path === '/metrics/articles') {
      const value = slowStrip ? 9 : 2
      return { body: { data: [metricItem({ value, computed_at: '2026-12-05T10:00:00Z' }), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] }, delay: slowStrip ? 300 : 0 }
    }
    if (path === '/metrics/articles/awaiting') {
      const value = slowStrip ? 2 : 9
      return { body: { data: metricItem({ value, computed_at: '2026-12-05T09:00:00Z' }) }, delay: slowStrip ? 0 : 300 }
    }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const strip = ['metrics', 'articles']
  const card = ['metric', 'articles', 'awaiting', '']
  const awaiting = () => cache.peek(strip).data.find((item) => item.metric === 'awaiting').data.value
  // The strip's request (an older scope) starts first and lands last, computed later: the card's poll still wins.
  const slow = cache.load(strip, '/metrics/articles')
  await cache.load(card, '/metrics/articles/awaiting')
  await slow
  assert.equal(awaiting(), 2, 'the slower strip never restores the older count')
  // The reverse: a card poll that started first never overrides the strip that started after it.
  order = 'card-first'
  cache.invalidate((other) => other[0] === 'metrics' || other[0] === 'metric')
  const late = cache.load(card, '/metrics/articles/awaiting')
  await cache.load(strip, '/metrics/articles')
  await late
  assert.equal(awaiting(), 2, 'the slower card poll never restores the older count')
})

test('a plotted table with repeated x labels draws every row; a stacked area keeps its comparison', async () => {
  const table = {
    kind: 'table',
    columns: [{ key: 'region', label: 'Region', cell: { type: 'text' } }, { key: 'day', label: 'Day', cell: { type: 'date' } }, { key: 'sales', label: 'Sales', cell: { type: 'number', format: fmt.number() } }],
    rows: [['North', '2026-12-01', 3], ['North', '2026-12-01', 4], ['South', '2026-12-02', 5]],
    chart: { kind: 'bars', x: 'region', series: ['sales'], right_y: null, stacked: false, picker: [] }, empty_text: null,
  }
  const stacked = chartData({ chart: 'area', stacked: true, series: [{ key: 'a', label: 'A', values: [3, 5, 4], tone: null }, { key: 'b', label: 'B', values: [2, 1, 6], tone: null }], compare: { label: 'previous', values: [1, 2, 3], value: null, change: null } })
  const app = await mount('/pages/ops', m27Page([m27Slot('sales'), m27Slot('trend', 'chart')]), (method, path) => {
    if (path.startsWith('/pages/ops/items/sales')) return { body: m27Item('sales', table) }
    if (path.startsWith('/pages/ops/items/trend')) return { body: m27Item('trend', stacked) }
    return incidental(method, path)
  })
  const { plotData } = app.dom.window.__backroomPresentation
  const chart = plotData(table, table.chart, ['sales'])
  assert.equal(new Set(chart.categories).size, 3, 'each row its own position')
  assert.deepEqual(chart.categories.map((label) => label.replace(/​/g, '')), ['North', 'North', 'South'], 'reading the same')
  assert.deepEqual(plotData(table, { ...table.chart, x: 'day' }, ['sales']).x, { type: 'category' }, 'repeated dates fall back to categories')
  assert.ok(app.$('[data-slot=sales] svg.ts-chart'), 'the chart renders')
  assert.ok(app.$('[data-slot=sales] [role=alert]') === null)
  assert.ok(app.$('[data-slot=trend] svg.ts-chart path[stroke-dasharray]'), 'the stacked area draws the dashed comparison')
})

test('a localized table shows its badge text as sent', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Other: 'Прочее (app)' } }
  const table = { kind: 'table', columns: [{ key: 'state', label: 'State', cell: { type: 'badge', tones: [['Other', 'warning']] } }], rows: [['Other']], empty_text: null }
  const app = await mount('/pages/ops', m27Page([m27Slot('sent', 'table'), m27Slot('plain', 'table')]), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    if (path.startsWith('/pages/ops/items/sent')) return { body: { data: widgetItem('sent', table, { localized: true }) } }
    if (path.startsWith('/pages/ops/items/plain')) return { body: m27Item('plain', table) }
    return incidental(method, path)
  }, { bootstrap: ruBootstrap })
  assert.equal(app.$('[data-slot=sent] tbody td').textContent, 'Other', 'as sent')
  assert.equal(app.$('[data-slot=plain] tbody td').textContent, 'Прочее (app)', 'looked up as before')
})

test('a localized sortable table names its columns as sent', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Other: 'Прочее (app)' } }
  const table = { kind: 'table', sortable: true, columns: [{ key: 'name', label: 'Other', cell: { type: 'text' } }], rows: [['x']], empty_text: null }
  const app = await mount('/pages/ops', m27Page([m27Slot('sent', 'table')]), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    if (path.startsWith('/pages/ops/items/sent')) return { body: { data: widgetItem('sent', table, { localized: true }) } }
    return incidental(method, path)
  }, { bootstrap: ruBootstrap })
  const sort = app.$('[data-slot=sent] thead button')
  assert.match(sort.getAttribute('aria-label'), /Other/)
  assert.doesNotMatch(sort.getAttribute('aria-label'), /Прочее/)
})

test('a localized item shows its data as sent; another item\'s labels are still looked up', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: { 'chart.other': 'Прочее' }, app: { Other: 'Прочее (app)', Closed: 'Закрыто', Shelves: 'Полки' } }
  const entries = { kind: 'key_value', entries: [{ label: 'Other', value: 1, format: null, tone: null }, { label: 'Closed', value: 2, format: null, tone: null }] }
  const app = await mount('/pages/ops', m27Page([m27Slot('sent', 'key_value', { title: 'Shelves' }), m27Slot('plain', 'key_value')]), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    if (path.startsWith('/pages/ops/items/sent')) return { body: { data: widgetItem('sent', entries, { title: 'Shelves', localized: true }) } }
    if (path.startsWith('/pages/ops/items/plain')) return { body: m27Item('plain', entries) }
    return incidental(method, path)
  }, { bootstrap: ruBootstrap })
  const labels = (slot) => app.$$(`[data-slot=${slot}] dt`).map((term) => term.textContent)
  assert.deepEqual(labels('sent'), ['Other', 'Closed'], 'as sent: a kernel word and an app string alike')
  assert.deepEqual(labels('plain'), ['Прочее', 'Закрыто'], 'looked up as before')
  assert.match(app.$('[data-slot=sent]').textContent, /Полки/, 'the title still translates')
})

test('a provider board filter loads its options from the board\'s route and keeps an unknown value for the server', async () => {
  const filters = [...m19bFilters(), { name: 'site', label: 'Site', kind: 'select', multiple: false, options: 'dynamic', default: null }]
  const items = [...m19bItems(), m19bItem('sites', { title: 'Sites', filters: ['site'] })]
  const app = await mount('/?filter[site]=ber', m19bSchema(items, filters), (method, path) => {
    if (path.startsWith('/filters/site/options')) return { body: { data: [{ value: 'ams', label: 'Amsterdam' }, { value: 'ber', label: 'Berlin' }] } }
    return m19bApi()(method, path)
  })
  await sleep(50)
  assert.equal(app.dom.window.location.search, '?filter[site]=ber', 'not dropped: the provider decides')
  assert.ok(widgetCalls(app).includes('/widgets/sites?filter[site]=ber'))
  const select = filterSelect(app, 'Site')
  assert.deepEqual([...select.options].map((option) => option.textContent), ['All', 'Amsterdam', 'Berlin'])
  assert.equal(select.value, 'ber')
  assert.deepEqual(app.calls.filter((call) => call.path.startsWith('/filters/')).map((call) => call.path), ['/filters/site/options?limit=200'])
})

test('a provider board filter shows only the default values it offers, as the server applies them; a chosen value stays', async () => {
  const filters = [...m19bFilters(), { name: 'site', label: 'Site', kind: 'select', multiple: false, options: 'dynamic', default: ['south'] }]
  const items = [...m19bItems(), m19bItem('sites', { title: 'Sites', filters: ['site'] })]
  const api = (method, path) => (path.startsWith('/filters/site/options') ? { body: { data: [{ value: 'north', label: 'North' }] } } : m19bApi()(method, path))
  const app = await mount('/', m19bSchema(items, filters), api)
  await sleep(50)
  assert.equal(filterSelect(app, 'Site').value, '', '"south" isn\'t offered: no site applies')
  const chosen = await mount('/?filter[site]=east', m19bSchema(items, filters), api)
  await sleep(50)
  assert.equal(filterSelect(chosen, 'Site').value, 'east', 'an explicit value is the server\'s to judge')
})

test('a provider board filter says when its options fail; a searched pick returns focus and the search clears', async () => {
  const filters = [...m19bFilters(), { name: 'site', label: 'Site', kind: 'select', multiple: false, options: 'dynamic', default: null }]
  const items = [...m19bItems(), m19bItem('sites', { title: 'Sites', filters: ['site'] })]
  const failed = await mount('/', m19bSchema(items, filters), (method, path) => {
    if (path.startsWith('/filters/site/options')) return { status: 500, body: { error: { code: 'internal', message: 'Boom' } } }
    return m19bApi()(method, path)
  })
  await sleep(50)
  assert.match(filterBar(failed).textContent, /Couldn't load the choices/)

  const sites = Array.from({ length: 25 }, (_, n) => ({ value: `s${n}`, label: `Site ${n}` }))
  const app = await mount('/', m19bSchema(items, filters), (method, path) => {
    if (path.startsWith('/filters/site/options')) return { body: { data: sites } }
    return m19bApi()(method, path)
  })
  await sleep(50)
  const anchor = [...filterBar(app).querySelectorAll('button[aria-haspopup=dialog]')].find((button) => button.textContent.startsWith('Site'))
  await app.click(anchor)
  await app.type(app.$('[role=dialog] input'), 'Site 2')
  await app.click(app.$$('[role=dialog] button').find((button) => button.textContent === 'Site 21'))
  assert.equal(app.dom.window.location.search, '?filter[site]=s21')
  assert.ok(app.dom.window.document.activeElement === anchor === true, 'focus returns to the filter')
  await app.click(anchor)
  assert.equal(app.$('[role=dialog] input').value, '', 'the search starts empty again')
})

test('the peek shows the fields the record page shows; a target the viewer can\'t open gets no link or peek', async () => {
  const cities = (schema) => schema.resources.find((resource) => resource.slug === 'cities')
  const tweak = (schema) => {
    cities(schema).fields.push(
      field('capital', { type: 'boolean' }),
      field('mayor', { type: ['string', 'null'] }, { visible_when: { op: 'eq', col: 'capital', val: true } }),
      field('districts', { type: 'array', items: { type: 'integer' } }, { kind: 'many', relation_kind: 'many', many: { mode: 'tab', max_items: 50, pivot: [], target: 'tags', detach_needs_approval_for_bots: false } }),
    )
  }
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { body: { data: { id: 3, name: 'Utrecht', capital: false, mayor: 'Kept', districts: [] }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : null), { tweak })
  await app.click(cityLink(app).parentElement.querySelector('[data-peek]'))
  const sheet = app.$('[role=dialog] [data-peek-sheet]').textContent
  assert.match(sheet, /Utrecht/)
  assert.doesNotMatch(sheet, /mayor|Kept/, 'a field hidden by its condition stays hidden')
  assert.doesNotMatch(sheet, /districts/, 'a tab-mode many field is a tab, not a field')

  const sealed = (schema) => {
    cities(schema).abilities = { ...cities(schema).abilities, get: false, create: false, update: false, delete: false }
  }
  const closed = await m28bLinked(() => null, { tweak: sealed })
  assert.equal(closed.$$('tbody a').some((link) => link.textContent === towns[3]), false, 'no link')
  assert.match(closed.$('tbody').textContent, /Utrecht/, 'the label shows')
  assert.equal(Boolean(closed.$('tbody [data-peek]')), false, 'no peek')
})

test('the page\'s own banner paints with the first frame of main, without a /banner read, and a later mount revalidates it', async () => {
  const first = { body: { banner: m30Banner({ id: 'from-page', dismissible: false }) }, etag: '"p1"' }
  const frames = []
  const watch = (window) => {
    // The first frame that has `main`: did it already carry the banner?
    const observer = new window.MutationObserver(() => {
      const main = window.document.getElementById('main')
      if (!main || frames.length) return
      frames.push(Boolean(main.querySelector('[data-banner]')))
      observer.disconnect()
    })
    observer.observe(window.document.getElementById('root'), { childList: true, subtree: true })
  }
  let hasBanner = true
  const schema = () => {
    const body = m30BannerSchema()
    body.panel.has_banner = hasBanner
    return body
  }
  const app = await mount('/', schema, (method, path) => (path === '/banner' ? { status: 304, body: null, headers: { ETag: '"p1"' } } : incidental(method, path)), { bootstrap: { banner: first }, before: watch })
  assert.deepEqual(frames, [true], 'the banner is in main\'s first frame: nothing below it moves')
  assert.equal(app.$('[data-banner]')?.dataset.banner, 'from-page')
  assert.equal(app.headers.filter((call) => call.path === '/banner').length, 0, 'no read for the banner the page brought')

  hasBanner = false
  cacheApi(app).revoke('banner:off')
  for (let tries = 0; tries < 20 && app.$('[data-banner]'); tries++) await sleep(50)
  hasBanner = true
  cacheApi(app).revoke('banner:on')
  for (let tries = 0; tries < 20 && app.headers.filter((call) => call.path === '/banner').length < 1; tries++) await sleep(50)
  await sleep(100)
  const reads = app.headers.filter((call) => call.path === '/banner')
  assert.equal(reads.length, 1, 'a remount reads it')
  assert.equal(reads[0].headers['If-None-Match'], '"p1"', 'with the page\'s ETag')
  assert.equal(app.$('[data-banner]')?.dataset.banner, 'from-page', 'and a 304 keeps it')
})

test('the top bar\'s trail inside main follows the page on screen, so a held navigation never moves the old page', async () => {
  const schema = m31Manifest()
  let slow = false
  const api = m31Api((_, path) => {
    const key = path.match(/^\/resources\/orders\/records\/(\d+)(\?|$)/)?.[1]
    if (key) return { body: record({ id: Number(key), title: `Order ${key}` }), delay: slow ? 400 : 0 }
    if (/^\/resources\/orders(\?|$)/.test(path) && slow) return { body: listBody(rows3()), delay: 400 }
    return null
  })
  const app = await mount('/resources/orders/records/1', schema, api)
  const trail = () => app.$('main nav[aria-label="Breadcrumb"]')
  for (let tries = 0; tries < 20 && !trail(); tries++) await sleep(50)
  assert.ok(trail(), 'a record shows its trail')
  const firstChild = () => app.$('main').firstElementChild
  const before = firstChild()
  slow = true
  // Leaving the record: the list's rows are held back, so the record stays on screen.
  const go = (to) => {
    app.dom.window.history.pushState({}, '', `/admin${to}`)
    app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate', { state: {} }))
  }
  go('/resources/orders')
  await sleep(30)
  assert.ok(trail(), 'the record on screen keeps its trail while the list loads')
  assert.ok(firstChild() === before, 'nothing above the record changed')
  for (let tries = 0; tries < 40 && trail(); tries++) await sleep(50)
  assert.ok(trail() === null, 'the list, once shown, has none')

  // Entering a record from the list: no trail appears above the list before the record paints.
  go('/resources/orders/records/2')
  await sleep(30)
  assert.ok(trail() === null, 'the list on screen gets no trail while the record loads')
  for (let tries = 0; tries < 40 && !trail(); tries++) await sleep(50)
  assert.ok(trail(), 'the record brings its trail')
})

test('a wide page is wide in both layouts', async () => {
  for (const navigation of ['top_bar', undefined]) {
    const app = await mount('/', withDashboard(m31Manifest({ navigation }), [], { columns: 6 }), m31Api())
    assert.ok(app.$('main').className.split(' ').includes('max-w-[96rem]'), `${navigation}: ${app.$('main').className}`)
    const narrow = await mount('/resources/orders', m31Manifest({ navigation }), m31Api())
    assert.ok(narrow.$('main').className.split(' ').includes('max-w-7xl'), `${navigation}: ${narrow.$('main').className}`)
  }
})

test('focus, hover and the current page look different in a menu', async () => {
  const app = await mount('/resources/orders', m31Manifest(), m31Api())
  await app.click(m31Trigger(app, 'Shop'))
  const [current, other] = app.$$('[role=menu] [role=menuitem]').map((item) => item.className.split(' '))
  assert.ok(other.includes('hover:bg-muted') && other.includes('focus-visible:ring-2') && !other.includes('focus-visible:bg-muted'), other.join(' '))
  assert.ok(!current.includes('bg-muted'), `the current page isn't the hover fill: ${current.join(' ')}`)
  assert.ok(current.includes('font-semibold'), current.join(' '))
})

// Robustness and accessibility of the shell, forms and menus.

test('a malformed escape in the address shows "not found", not a blank page', async () => {
  const app = await mount('/resources/articles/records/%E0%A4%A', m12Manifest(), () => page([]))
  await sleep(100)
  assert.match(app.$('#root').textContent, /Page not found/)
  assert.ok(app.$('main'), 'the shell is still there')
})

test('craft: a chart tooltip is a card with a row per series (swatch, label, aligned value), then the total', async () => {
  const data = chartData({
    chart: 'bar', stacked: true,
    series: [{ key: 'paid', label: 'Paid', values: [3, 5, 4], tone: 'positive' }, { key: 'refunded', label: 'Refunded', values: [1, 2, 0], tone: 'critical' }],
  })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, () => ({ body: { data: widgetItem('mix', data) } }))
  const svg = app.$('[data-slot="mix"] svg.ts-chart')
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focus'))
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(30)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
  await sleep(30)
  const live = app.$('[data-slot="mix"] .chart-view [role=status]').textContent
  assert.match(live, /Paid \d, Refunded \d, total \d/, 'the live region keeps the sentence')
  const tip = app.$('.chart-tip')
  assert.ok(tip, 'a tooltip')
  assert.ok(tip.classList.contains('ts-chart-tooltip'), 'the engine\'s own tooltip')
  assert.ok(tip.dataset.tsChartTooltipPortal, 'portalled out of the card (the top layer, or the end of <body>): no card clips it')
  assert.equal(tip.getAttribute('aria-hidden'), 'true', 'the live region speaks; the card is for the eye')
  assert.equal(tip.getAttribute('aria-label'), live, 'and its own label says the same')
  const card = tip.querySelector('[data-tip-card]')
  assert.match(card.className, /max-w-64/)
  const rows = [...card.querySelectorAll('[data-tip-row]')]
  assert.equal(rows.length, 3, 'two series and the total')
  assert.deepEqual(rows.slice(0, 2).map((row) => row.querySelector('span.truncate').textContent), ['Paid', 'Refunded'])
  assert.ok(rows.slice(0, 2).every((row) => row.querySelector('svg')), 'each series has its swatch')
  assert.equal(rows[0].querySelector('circle').style.fill, 'var(--positive)', 'in the series\' own colour')
  assert.ok(rows.every((row) => /tabular-nums/.test(row.querySelector('[data-numeric]').className)), 'aligned figures')
  assert.match(rows[2].textContent, /Total/)
  assert.ok(card.querySelector('[data-tip-title]').textContent.length > 0, 'the category on top')
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.ok(!app.$('.chart-tip') || app.$('.chart-tip').hidden, 'Escape lets go of the point')
  assert.equal(app.$('[data-slot="mix"] .chart-view [role=status]').textContent, '', 'and the live region clears')
})

test('the list footer sticks to the bottom of the screen over an opaque surface, and says how tall it is', async () => {
  const wide = (window) => { window.matchMedia = (query) => ({ matches: query === '(min-width: 40rem)', addEventListener() {}, removeEventListener() {} }) }
  const app = await mount('/resources/articles', m10Manifest(), m31Api(), { before: wide })
  const footer = app.$('[data-list-footer]')
  assert.ok(footer, 'a footer')
  const classes = footer.className.split(' ')
  for (const name of ['bg-surface', 'sm:sticky', 'sm:bottom-0']) assert.ok(classes.includes(name), footer.className)
  assert.ok(footer.querySelector('nav, [aria-label="Next page"]'), 'the pager is in it')
  const inset = (page) => page.dom.window.document.documentElement.style.getPropertyValue('--backroom-bottom-inset')
  assert.equal(inset(app), '8px', 'its height (none in this DOM) plus the gap')
  go(app, 'Dashboard')
  assert.ok(await waitFor(() => inset(app) === ''), 'gone with the list')
  const narrow = (window) => { window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) }
  const phone = await mount('/resources/articles', m10Manifest(), m31Api(), { before: narrow })
  assert.ok(phone.$('[data-list-footer]'))
  assert.equal(inset(phone), '', 'a phone\'s footer sits below the rows')
})

test('craft: the board fills the holes a narrower band leaves, and a strip of equal tiles divides evenly', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { packBoard } = app.dom.window.__backroomPresentation
  const covered = (placed, cols) => {
    const cells = new Set()
    for (const spot of placed) {
      for (let row = spot.row; row < spot.row + spot.rows; row++) {
        for (let col = spot.col; col < spot.col + spot.span; col++) {
          assert.ok(!cells.has(`${row}:${col}`), 'no overlap')
          cells.add(`${row}:${col}`)
        }
      }
    }
    const bottom = Math.max(...placed.map((spot) => spot.row + spot.rows))
    return cells.size === bottom * cols
  }
  // Packed for four columns, shown on three: 2 × 2 charts beside 1 × 1 figures.
  const slots = [{ span: 2, rows: 2 }, { span: 1, rows: 1 }, { span: 2, rows: 2 }, { span: 1, rows: 1 }, { span: 2, rows: 2 }]
  assert.ok(covered(packBoard(slots, 3), 3), 'three columns: no hole')
  assert.ok(covered(packBoard(slots, 4), 4), 'four columns: no hole')
  const exact = packBoard([{ span: 2, rows: 1 }, { span: 2, rows: 1 }], 4)
  assert.deepEqual(exact.map((spot) => [spot.col, spot.span]), [[0, 2], [2, 2]], 'a board that already packs is left as it is')
  assert.deepEqual(packBoard([{ span: 1, rows: 1 }, { span: 1, rows: 1 }, { span: 1, rows: 1 }], 2, 'rows').map((spot) => spot.span), [1, 1, 2], 'the last row\'s lone tile takes the row')
})

test('craft: a bar chart\'s tip keeps its height, clears the hot column and flips sides once', async () => {
  const categories = ['2026-12-01', '2026-12-02', '2026-12-03', '2026-12-04', '2026-12-05', '2026-12-06']
  const data = chartData({ chart: 'bar', categories, series: [series('orders', 'Orders', [3, 50, null, 4, 9, 1])], total: 67 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })), { before: layOutCharts })
  const { svg, seen } = await walkTip(app, 'mix', categories.length)
  assert.ok(seen.every((spot) => spot.shown), `every column shows a tip, the empty one too: ${seen.map((spot) => spot.shown)}`)
  assert.match(seen[2].label, /Dec 3/, 'the empty day is reachable')
  assert.equal(new Set(seen.map((spot) => spot.top)).size, 1, `one height for every column, saw ${seen.map((spot) => spot.top)}`)
  assert.ok(seen[0].top >= 100, 'never above the plot, so never over the card\'s title')
  const flips = seen.slice(1).filter((spot, index) => spot.side !== seen[index].side).length
  assert.ok(flips <= 1, `one change of side at most, saw ${seen.map((spot) => spot.side)}`)
  // The hot column's own extent, in the page: the tip sits beside it, not over it.
  for (const [index, spot] of seen.entries()) {
    const bars = [...app.$$('[data-slot="mix"] .ts-chart__marks [data-ts-key]')].filter((bar) => bar.getAttribute('data-ts-key').endsWith(`:${index}`) && bar.hasAttribute('x'))
    assert.ok(bars.length > 0, `column ${index} has a bar to measure`)
    for (const bar of bars) {
      const x = 100 + Number(bar.getAttribute('x'))
      const right = x + Number(bar.getAttribute('width'))
      assert.ok(spot.left >= right + 4 || spot.left + 150 <= x - 4, `column ${index}: the tip clears the bar (${x}–${right}, tip at ${spot.left})`)
    }
  }
  assert.ok(app.$('[data-slot="mix"] [data-ts-key="crosshair-0:x-band"]'), 'a band behind the hot column')
  assert.ok(app.$('.chart-tip')?.dataset.tipGlide === undefined, 'the tip jumps between columns: a glide reads as lag under the pointer')
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(20)
  assert.ok(app.$('.chart-tip').hidden, 'Escape puts it away')
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.doesNotMatch(css, /\.chart-tip[^{]*\{[^}]*transition:left/, 'no stylesheet rule animates the tip between columns')
})

test('craft: a line chart\'s tip reaches every hour, at one height, with a hairline and no band', async () => {
  const categories = Array.from({ length: 24 }, (_, hour) => `2026-12-09T${String(hour).padStart(2, '0')}:00:00Z`)
  const values = Array.from({ length: 24 }, (_, hour) => (hour % 5 === 0 ? 0 : hour * 3))
  const data = chartData({ x: { type: 'date', bucket: 'hour' }, categories, series: [series('views', 'Views', values)], total: 600 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('views', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('views', data) } })), { before: (window) => {
    layOutCharts(window)
    // A window just wider than the chart, so the tip has to change sides once on its way across.
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 560 })
  } })
  const { svg, seen } = await walkTip(app, 'views', 24)
  svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(20)
  // A pointer at the top of the plot, well above a low point, still picks that hour.
  const tick = app.$(`[data-slot="views"] [data-ts-key="x-tick-rule:string:20:${categories[3]}"]`)
  svg.dispatchEvent(new app.dom.window.MouseEvent('pointermove', { clientX: 100 + Number(tick.getAttribute('x1')), clientY: 104, bubbles: true }))
  await sleep(20)
  assert.ok(!app.$('.chart-tip').hidden, 'the pointer shows a tip wherever it is over the plot')
  assert.equal(app.$('.chart-tip').getAttribute('aria-label'), seen[3].label, 'for the hour under it')
  assert.ok(seen.every((spot) => spot.shown), `all 24 hours have a tip: ${seen.map((spot) => spot.shown)}`)
  assert.equal(new Set(seen.map((spot) => spot.label)).size, 24, 'each its own hour')
  assert.equal(new Set(seen.map((spot) => spot.top)).size, 1, `at one height, saw ${seen.map((spot) => spot.top)}`)
  const flips = seen.slice(1).filter((spot, index) => spot.side !== seen[index].side).length
  assert.equal(flips, 1, `one change of side, saw ${seen.map((spot) => spot.side)}`)
  assert.ok(app.$('[data-slot="views"] [data-ts-key^="crosshair-"][data-ts-key$=":x-rule"]'), 'a hairline at the hot hour')
  assert.ok(app.$('[data-slot="views"] [data-ts-key$=":x-band"]') === null, 'not a band')
})

test('craft: on a sparse line chart, a pointer halfway between two days still picks the nearer one', async () => {
  const data = chartData({ series: [series('orders', 'Orders', [3, 50, 4])] })
  const schema = withDashboard(m10Manifest(), [widgetSlot('few', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('few', data) } })), { before: layOutCharts })
  const svg = app.$('[data-slot="few"] .chart-view svg.ts-chart')
  const at = (day) => Number(app.$(`[data-slot="few"] [data-ts-key^="x-tick-rule:"][data-ts-key$=":${data.categories[day]}"]`).getAttribute('x1'))
  // Just short of the middle of a wide gap, and at the top of the plot: far from every point.
  const x = at(0) + (at(1) - at(0)) * 0.45
  assert.ok(at(1) - at(0) > 2 * 48, 'the days are further apart than a default reach')
  svg.dispatchEvent(new app.dom.window.MouseEvent('pointermove', { clientX: 100 + x, clientY: 104, bubbles: true }))
  await sleep(20)
  assert.ok(app.$('.chart-tip') && !app.$('.chart-tip').hidden, 'a tip, not nothing')
  assert.match(app.$('.chart-tip').getAttribute('aria-label'), /Dec 1/, 'for the nearer day')
})

// ── DX polish: the dashboard title and navigation weights ───────────────────────────────────────

const dxDashboardApi = (method, path) => (path.startsWith(AWAITING) ? { body: { data: metricItem() } } : incidental(method, path))

/** Whether the command palette offers `label` as an entry. */
async function dxPaletteHas(app, label) {
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
  await sleep(50)
  const found = app.$$('[role=option]').some((option) => option.textContent.trim() === label)
  app.$('input[role=combobox]')?.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(50)
  return found
}

test('DX polish: the dashboard title names the nav entry, the header, the board, the breadcrumb, the tab and the palette entry', async () => {
  for (const navigation of [undefined, 'top_bar']) {
    const schema = withDashboard(m10Manifest(), [dashboardItem()], { title: 'Operations' })
    if (navigation) schema.panel = { ...schema.panel, navigation }
    const app = await mount('/', schema, dxDashboardApi)
    assert.equal(app.dom.window.__backroomNav().head[0].label, 'Operations', `${navigation}: the nav model`)
    assert.ok(app.$$('nav a').some((anchor) => anchor.textContent.trim() === 'Operations'), `${navigation}: the nav link`)
    assert.ok(!app.$$('nav a').some((anchor) => anchor.textContent.trim() === 'Dashboard'), `${navigation}: no default label`)
    assert.equal(app.$('main h1')?.textContent.trim(), 'Operations', `${navigation}: the page header`)
    assert.ok(app.$('.board[role=region][aria-label="Operations"]'), `${navigation}: the board's region`)
    if (navigation === 'top_bar') assert.ok(app.$('nav[aria-label="Breadcrumb"]') === null, 'top_bar omits a one-crumb trail')
    else assert.equal(app.$('nav[aria-label="Breadcrumb"]')?.textContent.trim(), 'Operations', `${navigation}: the breadcrumb`)
    assert.equal(app.dom.window.document.title, 'Operations · Test', `${navigation}: the tab`)
    assert.equal(await dxPaletteHas(app, 'Operations'), true, `${navigation}: the palette`)
    assert.equal(await dxPaletteHas(app, 'Dashboard'), false, `${navigation}: the palette's default label`)
  }
  // Without one, the locale's word, everywhere.
  const app = await mount('/', withDashboard(m10Manifest(), [dashboardItem()]), dxDashboardApi)
  assert.equal(app.dom.window.__backroomNav().head[0].label, 'Dashboard')
  assert.equal(app.$('main h1')?.textContent.trim(), 'Dashboard')
  assert.ok(app.$('.board[aria-label="Dashboard"]'))
  assert.equal(app.dom.window.document.title, 'Dashboard · Test')
  assert.equal(await dxPaletteHas(app, 'Dashboard'), true)
})

test('DX polish: the dashboard title goes through the language catalog once', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Operations: 'Операции', 'Операции': 'twice' } }
  const schema = withDashboard(m10Manifest(), [dashboardItem()], { title: 'Operations' })
  const app = await mount('/', schema, (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : dxDashboardApi(method, path)), { bootstrap: ruBootstrap })
  assert.equal(app.dom.window.__backroomNav().head[0].label, 'Операции')
  assert.equal(app.$('main h1')?.textContent.trim(), 'Операции')
  assert.equal(app.$('nav[aria-label="Breadcrumb"]')?.textContent.trim(), 'Операции')
})

test('chart header summaries: one chip shows where the total would, and summary names are backroom\'s words in the viewer\'s language', async () => {
  const categories = ['2026-12-01', '2026-12-02', '2026-12-03']
  const stat = (label, value, format = fmt.number(0)) => ({ label, value, format, tone: null })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const one = chartData({ categories, series: [series('orders', 'Orders', [3, 5, 4])], stats: [stat('Avg', 4, fmt.number(1))] })
  const single = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', one) } })))
  const lane = single.$('[data-slot=mix] [data-chart-stats]')
  assert.ok(!lane.classList.contains('hidden'), 'never hidden from sight')
  assert.equal(lane.textContent, 'Avg 4.0', 'an average of every day says nothing more')

  // A series named "Max" and a percentile-looking category stay the app's; the chips translate.
  const figures = chartData({
    chart: 'bar', x: { type: 'category' }, categories: ['p2024', 'Max'], series: [series('max', 'Max', [3, 5])],
    stats: [stat('Total', 8), stat('Avg', 4, fmt.number(1)), stat('Median', 4), stat('p95', 5)],
  })
  const catalog = { locale: 'ru', name: 'Русский', strings: { 'chart.total': 'Итого', 'chart.avg': 'Сред.', 'chart.median': 'Медиана', 'chart.min': 'Мин.', 'chart.max': 'Макс.' }, app: { Max: 'Максимум' } }
  const ruApi = (data, extra = {}) => (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : shellFirst(() => ({ body: { data: widgetItem('mix', data, extra) } }))(method, path))
  const ru = await mount('/', schema, ruApi(figures), { bootstrap: ruBootstrap })
  const chips = [...ru.$('[data-slot=mix] [data-chart-stats]').children].map((chip) => chip.firstElementChild.textContent)
  assert.deepEqual(chips, ['Итого', 'Сред.', 'Медиана', 'p95'], 'a percentile is notation')
  await ru.click(ru.$('[data-slot=mix] button[aria-pressed]'))
  const table = ru.$('[data-slot=mix] table')
  assert.match(table.querySelector('caption').textContent, /Итого 8 · Сред\. 4,0 · Медиана 4 · p95 5/)
  const heads = [...table.querySelectorAll('thead th')].map((th) => th.textContent)
  assert.equal(heads[1], 'Максимум', 'the series named "Max" reads as the app words it, not as a summary')
  assert.deepEqual([...table.querySelectorAll('tbody th')].map((th) => th.textContent), ['p2024', 'Максимум'])

  // The app's catalog may word a summary name itself.
  const maxStat = chartData({ categories, series: [series('orders', 'Orders', [3, 5, 4])], stats: [stat('Max', 5), stat('Min', 3)] })
  const worded = await mount('/', schema, ruApi(maxStat), { bootstrap: ruBootstrap })
  assert.deepEqual([...worded.$('[data-slot=mix] [data-chart-stats]').children].map((chip) => chip.firstElementChild.textContent), ['Максимум', 'Мин.'])

  // A localized item's labels are shown as sent.
  const sent = await mount('/', schema, ruApi(maxStat, { localized: true }), { bootstrap: ruBootstrap })
  assert.deepEqual([...sent.$('[data-slot=mix] [data-chart-stats]').children].map((chip) => chip.firstElementChild.textContent), ['Max', 'Min'])
})

test('an average trend\'s total is named "Avg" in the header and the table, in the viewer\'s language', async () => {
  const categories = ['2026-10-01', '2026-11-01', '2026-12-01']
  const data = chartData({ chart: 'area', x: { type: 'date', bucket: 'month' }, categories, series: [series('basket', 'Basket size', [2, 2.5, 1.5])], format: fmt.number(1), total: 2.1, total_kind: 'average' })
  const schema = withDashboard(m10Manifest(), [widgetSlot('basket', 'chart')])
  const en = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('basket', data) } })))
  const total = en.$('[data-slot=basket] [data-chart-total]')
  assert.equal(total.firstElementChild.textContent, 'Avg')
  assert.equal(total.getAttribute('title'), 'Avg 2.1')
  await en.click(en.$('[data-slot=basket] button[aria-pressed]'))
  assert.equal(en.$('[data-slot=basket] tfoot th').textContent, 'Avg')
  // A sum's total is still a total.
  const { total_kind: _, ...plain } = data
  const summed = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('basket', plain) } })))
  assert.equal(summed.$('[data-slot=basket] [data-chart-total]').firstElementChild.textContent, 'Total')
  const catalog = { locale: 'ru', name: 'Русский', strings: { 'chart.avg': 'Сред.', 'chart.total': 'Итого' }, app: {} }
  const ru = await mount('/', schema, (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : shellFirst(() => ({ body: { data: widgetItem('basket', data) } }))(method, path)), { bootstrap: ruBootstrap })
  assert.equal(ru.$('[data-slot=basket] [data-chart-total]').firstElementChild.textContent, 'Сред.')
})

test('a running day or hour ends its line in a dashed step and its tip says so far; an hour ahead does not', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('daily', 'chart')])
  const dashes = (app) => app.$$('[data-slot="daily"] .ts-chart__marks path').filter((path) => path.getAttribute('stroke-dasharray') === '3 3').length
  const day = (offset) => new Date(Date.now() - offset * 86_400_000).toISOString().slice(0, 10)
  const days = chartData({ categories: [day(2), day(1), day(0)], series: [series('revenue', 'Revenue', [900, 950, 200])], total: 2050 })
  const running = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('daily', days) } })), { before: layOutCharts })
  const { seen } = await walkTip(running, 'daily', 3)
  assert.match(seen.at(-1).label, /so far/, 'today says it is a part')
  assert.ok(seen.slice(0, -1).every((spot) => !/so far/.test(spot.label)), 'finished days do not')
  assert.equal(dashes(running), 1)
  const hour = (offset) => `${new Date(Math.floor(Date.now() / 3_600_000) * 3_600_000 - offset * 3_600_000).toISOString().slice(0, 13)}:00:00Z`
  const hourly = (categories) => chartData({ x: { type: 'instant', bucket: 'hour' }, categories, series: [series('visits', 'Visits', [4, 6, 1])], total: 11 })
  const thisHour = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('daily', hourly([hour(2), hour(1), hour(0)])) } })), { before: layOutCharts })
  assert.match((await walkTip(thisHour, 'daily', 3)).seen.at(-1).label, /so far/, 'the running hour says it is a part')
  assert.equal(dashes(thisHour), 1)
  // An hour that hasn't started isn't running (a day's zero-filled hours ahead end the chart).
  const ahead = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('daily', hourly([hour(0), hour(-1), hour(-2)])) } })), { before: layOutCharts })
  assert.ok((await walkTip(ahead, 'daily', 3)).seen.every((spot) => !/so far/.test(spot.label)))
  assert.equal(dashes(ahead), 0)
})

test('a chart header names its total: a muted "Total" beside the figure, in the viewer\'s language, shown only where it has room', async () => {
  const categories = ['2026-12-01', '2026-12-02', '2026-12-03']
  const data = chartData({ chart: 'bar', categories, series: [series('orders', 'Orders', [3, 5, 4])], total: 3052 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const en = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })))
  const total = en.$('[data-slot=mix] [data-chart-total]')
  assert.ok(total, 'the header shows the total')
  const [label, figure] = total.children
  assert.equal(label.textContent, 'Total')
  assert.match(label.className, /text-muted-foreground/, 'the label is quiet')
  assert.equal(figure.textContent, '3,052')
  assert.match(figure.className, /font-semibold/)
  assert.match(figure.className, /tabular-nums/)
  assert.equal(total.getAttribute('title'), 'Total 3,052')
  assert.ok(!total.classList.contains('hidden'), 'on a narrow card it moves under the header, never out of sight')
  assert.match(total.className, /whitespace-nowrap/)
  assert.match(total.className, /shrink-0/, 'never squeezed into a cut figure')

  const catalog = { locale: 'ru', name: 'Русский', strings: { 'chart.total': 'Итого' }, app: {} }
  const ru = await mount('/', schema, (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return shellFirst(() => ({ body: { data: widgetItem('mix', data) } }))(method, path)
  }, { bootstrap: ruBootstrap })
  const named = ru.$('[data-slot=mix] [data-chart-total]')
  assert.ok(named, 'the Russian header shows it too')
  assert.equal(named.firstElementChild.textContent, 'Итого')

  const donut = chartData({ chart: 'donut', categories, series: [series('orders', 'Orders', [3, 5, 4])], total: 12 })
  const round = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', donut) } })))
  assert.ok(round.$('[data-slot=mix] [data-chart-total]') === null, 'a donut says its total in its middle instead')
})

// ── ui-v11: chart headers, legends, tips, key-value rows and pinned totals ─────────────────────

/** Lays out a chart's header: the row `width` wide, its title 90 px on one line, a chip 110 px, a control 24 px. */
const layChartHead = (width) => (window) => {
  const proto = window.HTMLElement.prototype
  Object.defineProperty(proto, 'clientWidth', { configurable: true, get() { return this.hasAttribute?.('data-chart-head') ? width : 0 } })
  Object.defineProperty(proto, 'scrollWidth', { configurable: true, get() { return this.tagName === 'P' && this.parentElement?.hasAttribute('data-chart-head') ? 90 : 0 } })
  Object.defineProperty(proto, 'offsetWidth', {
    configurable: true,
    get() {
      if (this.parentElement?.hasAttribute('data-chart-summary')) return 110
      return this.parentElement?.hasAttribute('data-chart-head') ? 24 : 0
    },
  })
}

test('a chart\'s figures sit beside its title when the row has room, and under the header, every one in sight, when not', async () => {
  const day = (offset) => new Date(Date.now() - offset * 86_400_000).toISOString().slice(0, 10)
  const stat = (label, value) => ({ label, value, format: fmt.number(0), tone: null })
  // Today is running: the average of the two days that are over is 925, not the three days' 683.
  const data = chartData({ categories: [day(2), day(1), day(0)], series: [series('revenue', 'Revenue', [900, 950, 200])], total: 2050, stats: [stat('Total', 2050), stat('Avg', 925), stat('Max', 950)] })
  const schema = withDashboard(m10Manifest(), [widgetSlot('daily', 'chart')])
  const reply = shellFirst(() => ({ body: { data: widgetItem('daily', data) } }))

  const wide = await mount('/', schema, reply, { before: layChartHead(640) })
  const head = wide.$('[data-slot=daily] [data-chart-head]')
  const beside = head.querySelector('[data-chart-stats]')
  assert.ok(beside, 'beside the title in a wide row')
  assert.equal(beside.dataset.chartSummary, 'inline')
  assert.equal(beside.children.length, 3)

  const narrow = await mount('/', schema, reply, { before: layChartHead(300) })
  const slot = narrow.$('[data-slot=daily]')
  assert.ok(slot.querySelector('[data-chart-head] [data-chart-stats]') === null, 'not squeezed beside the title')
  const below = slot.querySelector('[data-chart-stats]')
  assert.equal(below.dataset.chartSummary, 'below')
  assert.ok(below.previousElementSibling === slot.querySelector('[data-chart-head]'), 'its own row, right under the header')
  assert.ok(below.classList.contains('flex-wrap') && !below.classList.contains('overflow-hidden'), below.className)
  assert.deepEqual([...below.children].map((chip) => chip.firstElementChild.textContent), ['Total', 'Avg', 'Max'], 'every figure, none hidden')

  // The average of the days that are over says so: a dotted label, its tooltip and a screen reader's words.
  const avg = [...below.children][1]
  assert.equal(avg.tagName, 'BUTTON', 'an average with a complete-period note is keyboard and touch focusable')
  assert.match(avg.getAttribute('title'), /^Avg: 925 · Average of 2 complete periods of 3: incomplete ones are left out$/)
  avg.dispatchEvent(new narrow.dom.window.Event('pointerdown', { bubbles: true }))
  avg.focus()
  await narrow.click(avg)
  const tip = avg.querySelector('[role="tooltip"]')
  assert.ok(tip, 'tapping or clicking opens the complete-period note even when focus precedes click')
  assert.match(tip.textContent, /Average of 2 complete periods of 3/)
  avg.dispatchEvent(new narrow.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(10)
  assert.ok(avg.querySelector('[role="tooltip"]') === null, 'Escape dismisses the note')
  assert.match(avg.firstElementChild.className, /decoration-dotted/)
  assert.match(avg.querySelector('.sr-only').textContent, /Average of 2 complete periods of 3/)
  assert.ok(![...below.children][0].querySelector('.sr-only'), 'a total covers every day: nothing to add')
})

test('an average is placed by the figures: every bucket says nothing, a left-out first or last bucket is counted', () => {
  return mount('/', m10Manifest(), () => ({ body: { data: [] } })).then((app) => {
    const { averageScope } = app.dom.window.__backroomPresentation
    const weeks = (values, extra = {}) => chartData({ x: { type: 'date', bucket: 'week' }, categories: values.map((_, index) => `2026-11-${String(index * 7 + 1).padStart(2, '0')}`), series: [series('orders', 'Orders', values)], ...extra })
    const data = weeks([100, 240, 238, 240, 60])
    assert.equal(averageScope(data, 175.6), null, 'the average of every week')
    assert.deepEqual(averageScope(data, '239.3'), { count: 3, total: 5 }, 'the partial first and last weeks left out')
    assert.deepEqual(averageScope(data, 194.5), { count: 4, total: 5 }, 'the running week left out')
    assert.equal(averageScope(data, 1000), null, 'no scope matches: no claim')
    assert.equal(averageScope(chartData({ x: { type: 'category' }, categories: ['a', 'b'], series: [series('n', 'N', [1, 3])] }), 1), null, 'only dated buckets')
    const stacked = weeks([10, 20, 30], { stacked: true, series: [series('a', 'A', [5, 10, 15]), series('b', 'B', [5, 10, 15])] })
    assert.deepEqual(averageScope(stacked, 15), { count: 2, total: 3 }, 'a stack averages its columns')
  })
})

test('a chart table\'s caption leaves out the total its footer shows, and wraps instead of cutting', async () => {
  const stat = (label, value) => ({ label, value, format: fmt.number(0), tone: null })
  const data = chartData({ total: 12, stats: [stat('Total', 12), stat('Avg', 4)] })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })))
  await app.click(app.$('[data-slot=mix] button[aria-pressed]'))
  const caption = app.$('[data-slot=mix] caption[data-chart-stats]')
  assert.equal(caption.textContent, 'Avg 4', 'the total is the footer\'s alone')
  assert.ok(!caption.classList.contains('truncate'), 'a caption is never cut')
  assert.equal(app.$('[data-slot=mix] tfoot').textContent, 'Total12')
})

test('a legend keeps every series in sight, and names a previous period\'s dashed line', async () => {
  const names = ['Harbor Supply', 'Juniper Trading', 'Meadow Works', 'Harbor Trading', 'Juniper Works', 'Harbor Works', 'Meadow Supply', 'Other']
  const many = chartData({ chart: 'bar', series: names.map((name, index) => series(`s${index}`, name, [1, 2, 3])) })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', many) } })))
  const legend = app.$('[data-slot=mix] .chart-legend')
  assert.equal(legend.querySelectorAll('button[aria-pressed]').length, 8)
  for (const name of ['max-h-12', 'overflow-y-auto']) assert.ok(!legend.classList.contains(name), `${name}: no key scrolls out of sight`)
  assert.ok(legend.classList.contains('flex-wrap'))
  assert.ok(legend.querySelector('[data-legend=compare]') === null, 'bars draw no previous period')

  const compare = { label: 'vs previous 3 days', value: 10, change: 20, values: [2, 4, 3] }
  const line = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', chartData({ compare })) } })))
  const key = line.$('[data-slot=mix] [data-legend=compare]')
  assert.ok(key, 'a single series with a previous period gets a key for the dashed line')
  assert.equal(key.textContent, 'vs previous 3 days')
  assert.equal(key.querySelector('line').getAttribute('stroke-dasharray'), '4 3')
  assert.equal(line.$$('[data-slot=mix] .chart-legend button').length, 0, 'one series is no toggle')
  const plain = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', chartData()) } })))
  assert.ok(plain.$('[data-slot=mix] .chart-legend') === null, 'one series alone needs no legend')
})

test('a donut\'s tip stays inside its plot, never over the card\'s title', async () => {
  const categories = ['Pending', 'Paid', 'Shipped', 'Refunded']
  const data = chartData({ chart: 'donut', x: { type: 'category' }, categories, series: [series('orders', 'Orders', [96, 172, 2573, 217])], total: 3058 })
  const schema = withDashboard(m10Manifest(), [widgetSlot('mix', 'chart')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('mix', data) } })), { before: layOutCharts })
  const svg = app.$('[data-slot="mix"] .chart-view svg.ts-chart')
  const height = Number((svg.getAttribute('viewBox') ?? '').split(' ')[3])
  const { seen } = await walkTip(app, 'mix', categories.length)
  assert.ok(seen.every((spot) => spot.shown), JSON.stringify(seen))
  for (const spot of seen) assert.ok(spot.top >= 100 && spot.top + 80 <= 100 + height + 0.5, `the tip (${spot.top}–${spot.top + 80}) stays within the plot (100–${100 + height})`)
  const { clampTip } = app.dom.window.__backroomPresentation
  assert.equal(clampTip(10, 80, 0, 160), 40, 'pushed down to clear the top')
  assert.equal(clampTip(150, 80, 0, 160), 120, 'pulled up to clear the bottom')
  assert.equal(clampTip(70, 80, 0, 160), 70, 'left where it fits')
  assert.equal(clampTip(10, 200, 0, 160), 80, 'taller than the plot: centred on it')
})

test('a right axis leaves room above its highest point', async () => {
  const app = await mount('/', m10Manifest(), () => ({ body: { data: [] } }))
  const { rightDomain } = app.dom.window.__backroomPresentation
  const [low, high] = rightDomain([series('orders', 'Orders', [35, 46, 40, null])]).domain()
  assert.equal(low, 35)
  assert.ok(high > 46, `room above the peak: ${high}`)
  assert.equal(rightDomain([series('orders', 'Orders', [null])]), null)
})

test('a key-value row moves a value that doesn\'t fit beside its label under it, instead of cutting it', async () => {
  const items = [widgetSlot('kv', 'key_value', { span: 1, rows: 2 })]
  const data = { kind: 'key_value', entries: [entry('Import window', '02:00–04:00 UTC'), entry('On call', 'ops')] }
  const app = await mount('/', withDashboard(m10Manifest(), items), (method, path) => (path.split('?')[0].endsWith('/kv') ? { body: { data: widgetItem('kv', data) } } : incidental(method, path)))
  const value = app.$$('[data-slot="kv"] dd').find((dd) => dd.textContent === '02:00–04:00 UTC')
  assert.ok(value)
  assert.ok(!value.classList.contains('max-w-[60%]'), 'no share of the row caps it')
  assert.ok(value.classList.contains('ml-auto') && value.classList.contains('shrink-0'), value.className)
  assert.equal(value.getAttribute('title'), '02:00–04:00 UTC')
  const row = value.parentElement
  assert.ok(row.classList.contains('flex-wrap'), 'the row wraps the value under the label when both can\'t share it')
})

test('rows scrolling under a table\'s pinned totals fade out above them, and not at the last row', async () => {
  const rows = Array.from({ length: 30 }, (_, index) => [`A-${index}`, index])
  const table = tableData([{ key: 'order', label: 'Order', cell: { type: 'text' } }, { key: 'n', label: 'N', cell: { type: 'number', format: fmt.number(0) } }], rows, { totals: [null, 435] })
  const schema = withDashboard(m10Manifest(), [widgetSlot('rows', 'table')])
  const app = await mount('/', schema, shellFirst(() => ({ body: { data: widgetItem('rows', table) } })))
  const box = app.$('[data-slot=rows] .card-scroll')
  const set = (top) => {
    for (const [name, value] of Object.entries({ scrollHeight: 1000, clientHeight: 300, scrollTop: top })) Object.defineProperty(box, name, { configurable: true, get: () => value })
    box.dispatchEvent(new app.dom.window.Event('scroll'))
  }
  set(0)
  await sleep(20)
  assert.equal(box.dataset.moreBelow, 'true', 'more rows below the ones in sight')
  set(700)
  await sleep(20)
  assert.equal(box.dataset.moreBelow, undefined, 'the last row is in sight: no fade')
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /\.card-scroll\[data-more-below\] tfoot\[data-totals\] td:before|\.card-scroll\[data-more-below\] tfoot\[data-totals\] td::before/, 'the fade sits above the pinned totals')
  for (const td of box.querySelectorAll('tfoot[data-totals] td')) {
    assert.ok(!td.classList.contains('truncate'), 'tfoot cells do not clip the ::before fade strip with overflow:hidden')
    assert.ok(td.firstElementChild?.classList.contains('truncate'), 'truncation stays on the inner span')
  }
})

const compact = (extra = {}) => ({ id: 'one', label: 'The list', resource: 'articles', per_page: 2, search: true, query: 'sort=title', columns: ['notes'], ...extra })

test('compact cards share reads, page by cursor, reset search and refresh a list-only dashboard', async () => {
  const schema = withDashboard(m12Manifest({ paging: 'cursor' }), [], { resource_lists: [compact(), compact({ id: 'two' }), compact({ id: 'broken', query: 'sort=id' })] })
  schema.resources[0].fields.at(-1)['x-admin'].sortable = true
  let fresh = false
  const calls = []
  const app = await mount('/', schema, (method, path) => {
    if (!isRows(path)) return incidental(method, path)
    const p = new URLSearchParams(path.split('?')[1])
    if (p.get('sort') === 'id') return { status: 500, body: { error: { code: 'server_error', message: 'Broken.' } } }
    calls.push(p)
    const next = p.has('cursor') || p.has('page')
    return { body: listBody([{ id: 2, title: 'Story', notes: next ? 'Second' : 'First' }], { page: next ? 2 : 1, per_page: 2, total: null, has_more: !next, ...(!next && !fresh ? { next_cursor: 'c2' } : {}) }) }
  })
  const el = (selector) => app.$('[data-resource-list=one] ' + selector)
  assert.equal(calls.length, 1)
  assert.deepEqual(Object.fromEntries(calls[0]), { sort: 'title', per_page: '2', count: 'false', fields: 'notes,id,title' })
  assert.match(app.$('[data-resource-list=broken]').textContent, /Broken/)
  assert.equal(el('tbody a').textContent, 'First')
  assert.equal(el('a').getAttribute('href'), '/admin/resources/articles?sort=title')
  await enterOn(app, el('button[aria-label="Next page"]'))
  assert.equal(calls.at(-1).get('cursor'), 'c2')
  await enterOn(app, el('button[aria-label="Previous page"]'))
  assert.equal(el('tbody a').textContent, 'First')
  await enterOn(app, el('button[aria-label="Next page"]'))
  assert.equal(el('tbody a').textContent, 'Second')
  assert.equal(app.$('[data-resource-list=two] tbody a').textContent, 'First')
  const before = calls.length
  fresh = true
  cacheApi(app).setSession('other')
  await sleep(350)
  assert.ok(calls.slice(before).some((p) => p.get('page') === '2'))
  assert.ok(calls.slice(before).every((p) => !p.has('cursor')))
  const search = el('input')
  await tabTo(app, search)
  await app.type(search, 'match')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  await sleep(200)
  assert.equal(calls.at(-1).get('q'), 'match')
  assert.ok(!calls.at(-1).has('page'))
  await enterOn(app, el('thead button'))
  assert.equal(el('th').getAttribute('aria-sort'), 'ascending')
  assert.equal(calls.at(-1).get('sort'), 'notes')
  await enterOn(app, el('thead button'))
  assert.equal(calls.at(-1).get('sort'), '-notes')
  const reads = calls.length
  await app.click(app.$('button[aria-label="Refresh the dashboard"]'))
  assert.ok(calls.length > reads)
})

test('compact cards fall back by offset on a refused cursor', async () => {
  const schema = withDashboard(m12Manifest({ paging: 'cursor' }), [], { resource_lists: [compact()] })
  const app = await mount('/', schema, (method, path) => {
    if (!isRows(path)) return incidental(method, path)
    if (path.includes('cursor=')) return { status: 422, body: { error: { code: 'validation_failed', message: 'Invalid.', fields: { cursor: ['Expired'] } } } }
    const next = path.includes('&page=2')
    return { body: listBody([{ id: 2, notes: next ? 'After' : 'Before' }], { page: next ? 2 : 1, per_page: 2, total: null, has_more: !next, ...(!next ? { next_cursor: 'expired' } : {}) }) }
  })
  await app.click(app.$('button[aria-label="Next page"]'))
  await sleep(250)
  assert.ok(app.calls.some((c) => c.path.includes('cursor=expired')))
  assert.match(app.$('tbody').textContent, /After/)
  await app.click(app.$('button[aria-label="Previous page"]'))
  assert.match(app.$('tbody').textContent, /Before/)
})

test('compact cards with the same id on separate page boards read their own queries', async () => {
  const sections = ['id', 'title'].map((name) => ({ kind: 'board', columns: 4, flow: 'dense', poll: null, items: [], resource_lists: [compact({ query: 'sort=' + name, columns: ['title'] })] }))
  const schema = m17PageSchema(sections, { actions: [] })
  const app = await mount('/pages/' + schema.pages[0].id, schema, (method, path) => isRows(path) ? page([{ id: 2, title: path.includes('sort=id') ? 'First' : 'Second' }]) : incidental(method, path))
  assert.deepEqual(app.$$('[data-resource-list] tbody').map((body) => body.textContent), ['First', 'Second'])
})

test('a section 409 conflict reload does not send a no-op save and lets the user restore their edits', async () => {
  let version = 's1'
  let patches = 0
  const app = await mount('/pages/ops', m17PageSchema([m17Section()]), m17PageApi({
    section: () => ({ body: m17Settings({ version, data: { shop_name: version === 's1' ? 'Mugs' : 'Theirs', note: '' } }) }),
    patch: (body) => {
      patches += 1
      if (patches === 1) {
        version = 's9'
        return { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
      }
      return { body: m17Saved({ version: 's10', data: { shop_name: body.shop_name, note: '' } }) }
    },
  }))
  await app.type(app.fieldInput('shop_name'), 'Mine')
  await app.submit()
  await sleep(150)
  assert.equal(app.fieldInput('shop_name').value, 'Theirs')
  // Clicking Save immediately with no changes must not fire a second no-op PATCH or claim saved.
  await app.submit()
  await sleep(100)
  assert.equal(patches, 1, 'no-op retry after conflict reload is ignored')
  // Clicking Overwrite with mine restores the draft so the user can save it cleanly.
  await app.click(app.$$('[data-section=settings] button').find((b) => /Overwrite with mine/.test(b.textContent)))
  assert.equal(app.fieldInput('shop_name').value, 'Mine')
  await app.submit()
  await sleep(150)
  assert.equal(patches, 2)
  assert.equal(app.writes().at(-1).body.shop_name, 'Mine')
})

test('toggling Table on a custom chart element swaps to the accessible data table', async () => {
  const tag = 'custom-strip-widget'
  const chart = chartData({ chart: 'bar', x: { type: 'category' }, categories: ['Pending', 'Paid'], series: [series('n', 'Orders', [12, 34])] })
  const item = widgetSlot('strip', 'chart', { title: 'Status strip', span: 4, rows: 2, element: tag })
  const schema = withDashboard(m9Manifest(), [item])
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/strip') ? { body: { data: widgetItem('strip', chart, { title: 'Status strip' }) } } : incidental(method, path)), {
    bootstrap: { extensions: [{ id: 'demo', elements: [tag], stylesheets: [] }] },
    before: (window) => {
      class Strip extends window.HTMLElement {
        connectedCallback() { this.textContent = 'CUSTOM-STRIP' }
      }
      window.customElements.define(tag, Strip)
    },
  })
  await waitFor(() => app.$(tag))
  assert.match(app.$('[data-shape=chart]').textContent, /CUSTOM-STRIP/)
  await app.click(app.$('button[aria-label="Table for Status strip"]'))
  assert.equal(app.$(tag), null, 'custom element yields to table when Table is pressed')
  assert.ok(app.$('[data-shape=chart] table'), 'data table is rendered')
  assert.match(app.$('[data-shape=chart] table').textContent, /Pending/)
})

test('custom date filter popover widens cleanly and disables Apply on an inverted range', async () => {
  const filters = [{ name: 'period', label: 'Period', kind: 'dates', multiple: false, default: '30d', options: [] }]
  const schema = withDashboard(m9Manifest(), [], { filters })
  const app = await mount('/', schema, incidental)
  const select = app.$('[data-board-filters] select')
  select.value = '\u0000custom'
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
  const popover = app.$('[role=dialog][aria-label="Period: custom range"]')
  assert.match(popover.className, /w-\[21rem\]/)
  const [from, to] = popover.querySelectorAll('input[type=date]')
  await app.type(from, '2026-12-07')
  await app.type(to, '2026-12-01')
  const apply = [...popover.querySelectorAll('button')].find((b) => b.textContent.trim() === 'Apply')
  assert.equal(apply.disabled, true, 'Apply is disabled for invalid range')
  assert.match(popover.querySelector('[role=alert]').textContent, /first no later than the last/)
})
