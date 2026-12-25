// SPA tests: record pages, tabs, related lists and relations.
import { dialogButton, enterOn, go, tabTo, waitFor } from './fixtures.mjs'
import assert from 'node:assert/strict'
import { after } from 'node:test'
import { NO_ACTORS, RECORD_ACTIONS, incidental, listBody, mount, open, record, shellRead, sleep, test } from './harness.mjs'
import { LOW, TRASHED_AT, actionEntry, article, articleSchema, atRect, awaiting, bare, cacheApi, card, city, cityLink, cityReads, completed, detachable, dx2Fields, dx2Rows, editableRecord, entry, field, fieldLinks, fine, hover, isRows, linkManifest, linkedRows, listPage, lists, m10Manifest, m11Names, m16Article, m16Manifest, m16Record, m16WriteManifest, m17LinkSchema, m17Orders, m17Shop, m28bLinked, m31Api, m31Manifest, m31Trigger, m32Until, m9Manifest, manifest, missingRecord, params, peek, pendingApproval, popTo, recordReply, relatedList, resourceEntry, ruBootstrap, toastTexts, topicsPage, trashFromRecord, trashSchema, trashedReply, widgetItem, widgetSlot, withDashboard, withTrash } from './fixtures.mjs'

test('a revalidated record never resets an edit in progress', async () => {
  let gets = 0
  const app = await mount('/resources/articles/records/1', articleSchema(), (method, path) => {
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'Original' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS }, delay: ++gets > 1 ? 200 : 0 }
    return incidental(method, path)
  })
  app.button('Edit').click()
  await sleep(30)
  const title = app.fieldInput('title')
  if (title) await app.type(title, 'My draft')
  await sleep(350)
  if (!title) await app.type(app.fieldInput('title'), 'My draft')
  await sleep(30)
  assert.equal(app.fieldInput('title').value, 'My draft')
})

test('leaving with unsaved changes asks first; saving does not', async () => {
  let saved = false
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method) => {
    if (method === 'PATCH') {
      saved = true
      return { body: { data: article({ title: 'Saved' }), version: 'v2', links: {} } }
    }
    return recordReply()
  })
  await app.click(app.button('Edit'))
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit')
  await app.type(app.fieldInput('title'), 'Changed')
  const unload = new app.dom.window.Event('beforeunload', { cancelable: true })
  app.dom.window.dispatchEvent(unload)
  assert.equal(unload.defaultPrevented, true)

  await app.click(app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles'))
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit', 'a link click is held')
  assert.match(app.$('[role=dialog]').textContent, /Discard unsaved changes/)
  await app.click(app.button('Keep editing'))
  assert.equal(app.fieldInput('title').value, 'Changed')

  app.dom.window.history.back()
  await sleep(250)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit', 'Back is held too')
  await app.click(app.button('Discard'))
  await sleep(250)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')

  await app.click(app.button('Edit'))
  await app.type(app.fieldInput('title'), 'Saved')
  await app.submit()
  await sleep(100)
  assert.ok(saved)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1', 'a save leaves without asking')
  assert.ok(app.$('[role=dialog]') === null)
})

test('Keep editing on Forward keeps the forward history', async () => {
  const app = await mount('/resources/articles/records/1', m9Manifest(), () => recordReply())
  await app.click(app.button('Edit'))
  await app.click(app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard'))
  assert.equal(app.dom.window.location.pathname, '/admin/')
  app.dom.window.history.back()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit')
  await app.type(app.fieldInput('title'), 'Changed')
  app.dom.window.history.forward()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit')
  await app.click(app.button('Keep editing'))
  app.dom.window.history.forward()
  await sleep(300)
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /Discard unsaved changes/, 'Forward is still there to ask about')
  await app.click(app.button('Discard'))
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/')
})

test('Activity shows changes to read-only values and names an empty update', async () => {
  const at = new Date().toISOString()
  const row = (id, before, after) => ({ id, trace_id: 't', surface: 'web', actor_id: 'user:1', actor_kind: 'human', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'ok', before, after, created_at: at, requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null })
  const app = await mount('/resources/articles/records/1?tab=activity', m9Manifest(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/audit')
      ? { body: { data: [row('e1', { updated_at: '2026-01-01T00:00:00Z' }, { updated_at: '2026-01-02T00:00:00Z' }), row('e2', { title: 'Same' }, { title: 'Same' })], page: 1, per_page: 20, total: 2, actors: NO_ACTORS } }
      : recordReply())
  const items = app.$$('main li').map((item) => item.textContent)
  assert.match(items[0], /user:1 saved this article/)
  assert.match(items[0], /updated_at/, 'the timestamp change is shown')
  assert.match(items[1], /user:1 saved this article/)
})

test('the banner drops a request when it expires', async () => {
  const soon = { ...pendingApproval, expires_at: new Date(Date.now() + 400).toISOString() }
  let expired = false
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/approvals?')) return { body: { data: expired ? [] : [soon], actors: NO_ACTORS } }
    return recordReply()
  })
  assert.match(app.$('main').textContent, /asked to publish/)
  expired = true
  await sleep(700)
  assert.equal(app.calls.filter((call) => call.path === '/resources/articles/records/1?with=pending').length, 2, 'the record (with its requests) revalidates when one expires')
  assert.doesNotMatch(app.$('main').textContent, /asked to publish/)
})

test('a delete that lost a race reloads instead of deleting', async () => {
  let reads = 0
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method) => {
    if (method === 'DELETE') return { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } }
    reads += 1
    return recordReply(article({ title: reads > 1 ? 'Newer' : 'Hello' }), reads > 1 ? 'v2' : 'v1')
  })
  await app.click(app.$('button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Delete'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  await sleep(200)
  assert.equal(app.preconditions[0], '"v1"')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  assert.equal(app.$('h1').textContent, 'Newer')
})

test('a request that arrives already expired is not shown', async () => {
  const late = { ...pendingApproval, expires_at: new Date(Date.now() - 1000).toISOString() }
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/approvals?') ? { body: { data: [late], actors: NO_ACTORS } } : recordReply())
  assert.doesNotMatch(app.$('main').textContent, /asked to publish/)
})

test('a response that links a record opens it', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
    method === 'POST'
      ? { body: completed({ result: null, message: 'Done.', tone: 'positive', visit: { resource: 'articles', id: '7' }, download: null }) }
      : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
  await app.click(app.button('Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  await sleep(100)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/7')
})

test('record activity labels bots, shows ids on hover, and hides redacted values', async () => {
  const audit = [
    { id: 'r1', trace_id: 't', surface: 'mcp', actor_id: 'agent:9', actor_kind: 'agent', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'ok', before: { title: 'A', meta: '[REDACTED]' }, after: { title: 'B', meta: '[REDACTED]' }, created_at: new Date().toISOString(), requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null },
  ]
  const app = await mount('/resources/articles/records/1?tab=activity', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/audit')) return { body: { data: audit, page: 1, per_page: 20, total: 1, actors: m11Names } }
    return recordReply()
  })
  const item = app.$$('main li').find((li) => li.textContent.includes('changed'))
  assert.match(item.textContent, /moderator changed/)
  assert.match(item.textContent, /bot/)
  assert.ok(item.querySelector('[title="agent:9 · agent"]'))
  assert.match(item.textContent, /MCP/)
  assert.doesNotMatch(item.textContent, /REDACTED/)
})

test('related lists send only readable fields, and a deleted record goes home', async () => {
  const schema = m9Manifest()
  const comments = schema.resources.find((resource) => resource.slug === 'comments')
  comments.fields = comments.fields.filter((field) => field['x-admin'].name !== 'id')
  schema.resources.find((resource) => resource.slug === 'articles').home = '?view=mine'
  const app = await mount('/resources/articles/records/1?tab=related.comments.article_id', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/comments')) return { body: { data: [], page: 1, per_page: 10, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    if (method === 'DELETE') return { status: 204, body: '' }
    return isRows(bare(path)) ? listPage([]) : recordReply()
  })
  await sleep(200)
  const related = app.calls.filter((call) => call.path.startsWith('/resources/comments')).map((call) => call.path)
  assert.ok(related.length > 0, 'the related list loaded')
  const fields = related.map((path) => new URLSearchParams(path.split('?')[1]).get('fields')?.split(',') ?? [])
  assert.ok(fields.every((names) => names.length > 0 && !names.includes('id')), related.join(' '))
  await app.click(app.$('button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Delete'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  await sleep(200)
  assert.equal(app.dom.window.location.pathname + app.dom.window.location.search, '/admin/resources/articles?view=mine')
})

test('related lists choose columns like the index, and show the range', async () => {
  const schema = m9Manifest()
  const comments = schema.resources.find((resource) => resource.slug === 'comments')
  comments.list_columns = ['id', 'text']
  const rows = Array.from({ length: 10 }, (_, index) => ({ id: index + 1, text: `Comment ${index + 1}`, article_id: 1 }))
  const app = await mount('/resources/articles/records/1?tab=related.comments.article_id', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/comments')) return { body: { data: rows, page: 1, per_page: 10, total: 25, has_more: true, has_more_exact: true, total_exact: true, labels: {} } }
    return recordReply()
  })
  await sleep(200)
  const card = app.$$('main table').at(-1).closest('div')
  const headers = [...card.querySelectorAll('thead th')].map((th) => th.textContent.trim())
  assert.deepEqual(headers, ['id', 'text'], 'list_columns order, the key included')
  const related = app.calls.filter((call) => call.path.startsWith('/resources/comments')).at(-1).path
  assert.deepEqual(new URLSearchParams(related.split('?')[1]).get('fields').split(','), ['id', 'text', 'article_id'])
  assert.match(app.$('main').textContent, /1–10 of 25/, 'the range footer')
})

test('table cells: actor chips from the side map, and record links only when allowed', async () => {
  const table = {
    kind: 'table',
    columns: [{ key: 'who', label: 'Who', cell: { type: 'actor' } }, { key: 'order', label: 'Order', cell: { type: 'record', resource: 'articles' } }],
    rows: [[{ kind: 'human', id: 'user:1' }, 1], [{ kind: 'agent', id: 'agent:9' }, 2]], empty_text: null,
  }
  const item = widgetItem('t', table, { actors: m11Names, records: { articles: { 1: { title: 'Hello', link: true }, 2: { title: 'Secret', link: false } } } })
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('t', 'table')]), (method, path) => (path.startsWith('/widgets/t') ? { body: { data: item } } : incidental(method, path)))
  const text = app.$('[data-slot="t"] tbody').textContent
  assert.match(text, /Ada Admin/)
  assert.match(text, /moderator/)
  const links = app.$$('[data-slot="t"] tbody a')
  assert.deepEqual(links.map((link) => link.textContent), ['Hello'])
  assert.equal(links[0].getAttribute('href'), '/admin/resources/articles/records/1')
})

test('a record at 390 px with three pending requests: one header box, one h-9 banner with "+2 more", one commit below it', async () => {
  const approvals = ['a1', 'a2', 'a3'].map((id, index) => ({ ...pendingApproval, id, created_at: new Date(Date.now() - (index + 1) * 60_000).toISOString() }))
  const before = (window) => {
    window.innerWidth = 390
    // Record each header box as it is inserted, and what was present when the tabs first appeared.
    window.__headers = []
    window.__firstTabs = null
    window.__observer = new window.MutationObserver(() => {
      // jsdom's teardown can deliver a last batch after the window closed.
      if (!window.document) return
      const header = window.document.querySelector('[data-record-header]')
      if (header && !window.__headers.includes(header.className)) window.__headers.push(header.className)
      if (!window.__firstTabs && window.document.querySelector('main [role=tab]')) {
        window.__firstTabs = { banner: Boolean(window.document.querySelector('[data-pending-banner]')), panels: window.document.querySelectorAll('main h2').length }
      }
    }).observe(window.document, { subtree: true, childList: true })
  }
  const app = await mount('/', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/approvals?')) return { body: { data: approvals, actors: NO_ACTORS } }
    if (path === '/resources/articles/records/1') return { ...recordReply(), delay: 300 }
    return { body: { data: [] }, delay: 300 }
  }, { before })
  popTo(app, '/resources/articles/records/1')
  await sleep(150)
  const placeholder = app.$('[data-record-header]')
  assert.ok(placeholder.closest('[data-pending]'), 'the placeholder is the header only')
  assert.ok(app.$('main [role=tab]') === null, 'nothing is painted below it')
  const slots = placeholder.querySelectorAll('[data-record-actions] .skeleton').length
  await sleep(400)
  const header = app.$('[data-record-header]')
  assert.equal(new Set(app.dom.window.__headers).size, 1, 'the placeholder and the real header have the same box')
  assert.equal(header.querySelector('[data-record-actions]').children.length, slots, 'the button slots come from the manifest')
  const banner = app.$('[data-pending-banner]')
  assert.match(banner.className, /\bh-9\b/)
  assert.match(banner.className, /flex-nowrap/)
  assert.match(banner.textContent, /\+2 more/)
  assert.equal([...banner.querySelectorAll('a')].at(-1).getAttribute('href'), '/admin/approvals?resource=articles&record=1')
  assert.ok(header.compareDocumentPosition(banner) & 4, 'the banner sits below the header')
  assert.ok(banner.compareDocumentPosition(app.$('main [role=tab]')) & 4, 'and above the tabs')
  assert.deepEqual(app.dom.window.__firstTabs, { banner: true, panels: 2 }, 'banner, tabs and panels arrived in one commit')
  app.dom.window.__observer?.disconnect()
})

test('a trashed record shows a banner, no Edit, and Restore', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  schema.resources[0].title_field = 'title'
  schema.resources[0].abilities = { ...schema.resources[0].abilities, create: true, update: true, delete: true, soft_delete: true, duplicate: true }
  schema.resources[0].actions = [
    actionEntry({ name: '@restore', label: 'Restore', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
  ]
  const app = await mount('/resources/articles/records/1?trashed=1', schema, (method, path) =>
    path.startsWith('/resources/articles/records/1') ? { body: { data: { id: 1, title: 'Gone' }, labels: {}, version: 'v', actions: { '@restore': null }, trashed: true } } : incidental(method, path))
  assert.ok(app.calls.some((call) => call.path === '/resources/articles/records/1?with=pending&trashed=with'), JSON.stringify(app.calls.map((call) => call.path)))
  const text = app.dom.window.document.body.textContent
  assert.match(text, /Deleted/)
  assert.ok(app.button('Restore'), 'Restore is a header button')
  assert.ok(!app.button('Edit'), 'no Edit on a trashed record')
})

test('a trashed record keeps its built-ins out of the More menu', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', trashSchema(), (method, path) =>
    path.startsWith('/resources/articles/records/1') ? { body: { data: { id: 1, title: 'Gone' }, labels: {}, version: 'v', actions: { '@restore': null }, trashed: true } } : incidental(method, path))
  assert.ok(app.button('Restore'))
  assert.ok(app.$('button[aria-label="More"]') === null, 'nothing left for the menu')
})

test('a trashed record reads under its own key, and Restore refetches through the write path and opens it live', async () => {
  let restored = false
  const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/@restore') {
      restored = true
      return { body: completed({ message: 'Restored 1 record.' }) }
    }
    if (path === '/resources/articles/records/1?with=pending&trashed=with') return { body: { data: article({ title: 'Gone', deleted_at: new Date().toISOString() }), labels: {}, version: 'v1', actions: { '@restore': null, '@force_delete': null }, ...(restored ? {} : { trashed: true }) } }
    if (path === '/resources/articles/records/1') return recordReply(article({ title: restored ? 'Back' : 'Stale live copy' }))
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  assert.equal(cache.peek(['record', 'articles', '1', '?with=pending&trashed=with']).trashed, true)
  assert.equal(cache.peek(['record', 'articles', '1', '?with=pending']), null, 'the live variant is a different entry')
  assert.match(app.$('main').textContent, /Deleted/)
  assert.deepEqual(app.$$('[data-record-actions] button').map((button) => button.textContent.trim()), ['Restore', 'Delete permanently'])
  await app.click(app.$$('[data-record-actions] button').find((button) => button.textContent.trim() === 'Restore'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Restore'))
  await sleep(150)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  assert.equal(app.dom.window.location.search, '', 'a restored record opens live')
  assert.match(app.$('main h1').textContent, /Back/)
  assert.doesNotMatch(app.$('main').textContent, /is in trash/)
  assert.ok(app.button('Edit'), 'a live record offers Edit again')
})

test('a trashed record keeps `trashed=1` across its tabs', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/records/1?with=pending&trashed=with')) return { body: { data: article(), labels: {}, version: 'v1', actions: {}, trashed: true } }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const tabs = app.$$('[role=tab]')
  assert.ok(tabs.length > 1, 'the record has tabs')
  await app.click(tabs[1])
  assert.match(app.dom.window.location.search, /^\?trashed=1&tab=/)
  await app.click(app.$$('[role=tab]')[0])
  assert.equal(app.dom.window.location.search, '?trashed=1')
})

test('a live 404 for a record revalidates its mounted trash view once, so it isn\'t stranded', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) => {
    if (path === '/resources/articles/records/1?with=pending&trashed=with') return trashedReply()
    if (path === '/resources/articles/records/1') return { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } }, delay: 150 }
    return incidental(method, path)
  })
  const trashedReads = () => app.calls.filter((call) => call.path === '/resources/articles/records/1?with=pending&trashed=with').length
  assert.match(app.$('main').textContent, /is in trash/)
  const before = trashedReads()
  // A live read of the same record (another tab's link, a stale list row), landing after the trash
  // view painted: the identity is revoked, and the trash view reads again once.
  await cacheApi(app).load(['record', 'articles', '1', '?with=pending'], '/resources/articles/records/1?with=pending').catch(() => {})
  await sleep(300)
  assert.equal(trashedReads(), before + 1, 'one fresh read of the trash view')
  assert.match(app.$('main').textContent, /is in trash/, 'and it still shows')
  await sleep(200)
  assert.equal(trashedReads(), before + 1, 'no loop')
})

test('a trashed record\'s live key is dropped, not refetched, and its trash view opens from Deleted', async () => {
  let deleted = false
  const app = await mount('/resources/articles/records/1', withTrash(m9Manifest()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') {
      deleted = true
      return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
    }
    if (path === '/resources/articles/records/1?with=pending&trashed=with') return trashedReply()
    if (path === '/resources/articles/records/1') return deleted ? { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } }, delay: 300 } : recordReply()
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await trashFromRecord(app)
  const deletedAt = app.calls.findIndex((call) => call.method === 'DELETE')
  await sleep(50)
  popTo(app, '/resources/articles/records/1?trashed=1')
  await sleep(600)
  const live = app.calls.slice(deletedAt).filter((call) => call.method === 'GET' && call.path === '/resources/articles/records/1?with=pending')
  assert.deepEqual(live, [], 'no live read of the trashed record')
  assert.match(app.$('main').textContent, /is in trash/, 'the trash view renders')
})

test('a recovery read\'s 404 answers for its own variant only, in either order', async () => {
  for (const order of ['404 first', '404 last']) {
    let trashedAsked = 0
    const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) => {
      if (path === '/resources/articles/records/1?with=pending&trashed=with') return { ...trashedReply(), delay: trashedAsked++ === 0 ? 0 : order === '404 first' ? 250 : 20 }
      if (path === '/resources/articles/records/1/duplicate') return { ...missingRecord, delay: order === '404 first' ? 20 : 250 }
      if (path === '/resources/articles/records/1') return missingRecord
      return incidental(method, path)
    })
    const cache = cacheApi(app)
    const trashedKey = ['record', 'articles', '1', '?with=pending&trashed=with']
    // A second mounted variant of the same record: its duplicate draft.
    const release = cache.mount(['record', 'articles', '1', '/duplicate'], '/resources/articles/records/1/duplicate')
    const count = (path) => app.calls.filter((call) => call.path === path).length
    const trashedReads = () => count('/resources/articles/records/1?with=pending&trashed=with')
    const before = trashedReads()
    assert.match(app.$('main').textContent, /is in trash/)
    // The live variant answers 404: both mounted siblings read again once.
    await cache.load(['record', 'articles', '1', '?with=pending'], '/resources/articles/records/1?with=pending').catch(() => {})
    await sleep(500)
    assert.equal(trashedReads(), before + 1, `${order}: one recovery read of the trash view`)
    assert.equal(count('/resources/articles/records/1/duplicate'), 1, `${order}: and one of the draft`)
    assert.ok(cache.peek(trashedKey), `${order}: the trash view's recovery is kept`)
    assert.match(app.$('main').textContent, /is in trash/, `${order}: and shows`)
    await sleep(300)
    assert.equal(trashedReads(), before + 1, `${order}: no loop`)
    release()
  }
})

test('list cells render their field links: external in a new tab, SPA through navigate without the row, paths plain', async () => {
  const opened = []
  const app = await mount('/resources/articles', linkManifest(), (method, path) =>
    isRows(path) ? { body: { data: linkedRows, page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {}, links: { 7: fieldLinks } } } : incidental(method, path), {
    before: (window) => { window.open = (url) => opened.push(url) },
  })
  const anchor = (text) => app.$$('tbody a').find((link) => link.textContent === text)
  const external = anchor('shop')
  assert.equal(external?.getAttribute('href'), 'https://shop.example.com/p/7')
  assert.equal(external.getAttribute('target'), '_blank')
  assert.equal(external.getAttribute('rel'), 'noopener noreferrer')
  assert.ok(external.querySelector('svg'), 'an external-link icon')
  const path = anchor('guide')
  assert.equal(path?.getAttribute('href'), '/horizon')
  assert.equal(path.getAttribute('target'), null)
  for (const text of ['A-8', 'other', 'none', 'plain']) assert.equal(anchor(text), undefined, `no link for ${text}`)
  const spa = anchor('A-7')
  assert.equal(spa?.getAttribute('href'), '/admin/resources/articles/records/9')
  const entries = app.dom.window.history.length
  const clicked = new app.dom.window.MouseEvent('click', { bubbles: true, cancelable: true, button: 0 })
  spa.dispatchEvent(clicked)
  await sleep(250)
  assert.equal(clicked.defaultPrevented, true)
  assert.equal(app.dom.window.history.length, entries + 1, 'one navigation')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/9', 'once, under the web path, and not the row')
  assert.deepEqual(opened, [])
})

test('a link on the title field shows as an icon beside the title in the list and the record header', async () => {
  const schema = linkManifest()
  schema.resources[0].title_field = 'number'
  const titleLinks = { number: { href: 'https://shop.example.com/orders/A-7', external: true, spa: null } }
  const app = await mount('/resources/articles', schema, (method, path) =>
    isRows(path) ? { body: { data: linkedRows, page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {}, links: { 7: titleLinks } } } : incidental(method, path))
  const icons = app.$$('tbody a[aria-label="Open link"]')
  assert.equal(icons.length, 1, 'only the linked row')
  assert.equal(icons[0].getAttribute('href'), 'https://shop.example.com/orders/A-7')
  assert.equal(icons[0].getAttribute('target'), '_blank')
  assert.equal(icons[0].getAttribute('rel'), 'noopener noreferrer')
  assert.ok(app.$$('tbody a').some((link) => link.textContent === 'A-7' && link.getAttribute('href') === '/admin/resources/articles/records/7'), 'the title still opens the record')
  const record = await mount('/resources/articles/records/7', schema, (method, path) =>
    path === '/resources/articles/records/7' ? { body: { data: linkedRows[0], version: '1', links: { 7: titleLinks }, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const header = record.$('[data-record-header] h1 a[aria-label="Open link"]')
  assert.equal(header?.getAttribute('href'), 'https://shop.example.com/orders/A-7')
  assert.equal(header.getAttribute('target'), '_blank')
})

test('a relation key depends on its parent; a reply after the parent\'s deletion is dropped and never restores it', async () => {
  const app = await mount('/', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/comments')) return { body: { data: [{ id: 9, text: 'late', article_id: 1 }], page: 1, per_page: 1, total: null, has_more: true, has_more_exact: true, total_exact: false, labels: {} }, delay: 150 }
    if (path === '/resources/articles/records/1') return recordReply()
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const latest = ['relation', 'articles', '1', 'latest.comments.article_id', '']
  const url = '/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1&sort=-id&per_page=1'
  // Deleted while the child list is in flight: the reply is dropped.
  const late = cache.load(latest, url)
  await sleep(20)
  cache.revoke('record:articles:1', { revalidate: false })
  await late
  assert.equal(cache.peek(latest), null, 'the late child-list reply is dropped')
  assert.equal(cache.isRevoked('record:articles:1'), true, 'and the parent stays revoked')
  // Revoked before the request started: still dropped, still revoked.
  await cache.load(latest, url)
  assert.equal(cache.peek(latest), null, 'a request started after the revocation is dropped too')
  assert.equal(cache.isRevoked('record:articles:1'), true, 'a relation reply never unrevokes its parent')
  // Only a record reply restores the parent; then the relation view stores again.
  await cache.load(['record', 'articles', '1', ''], '/resources/articles/records/1')
  assert.equal(cache.isRevoked('record:articles:1'), false, 'a record reply restores the parent')
  await cache.load(latest, url)
  assert.ok(cache.peek(latest), 'the relation view stores once the parent is back')
  // A revoked parent drops every stored relation view of it.
  cache.revoke('record:articles:1', { revalidate: false })
  assert.equal(cache.peek(latest), null, 'a revoked parent drops its relation views')
})

test('a write refreshes the views of every resource that lists it in depends_on, and a write to S its relation views', async () => {
  const app = await mount('/', m16Manifest(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : { body: path.includes('/relations/') ? { ...listBody([], { per_page: 10 }), pivot: {}, relations: {} } : listBody([], { per_page: 10 }) })
  const cache = cacheApi(app)
  const gets = (prefix) => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith(prefix)).length
  const list = ['list', 'articles', '?fields=product_name']
  const tab = ['relation', 'articles', '1', 'many.topics', '?per_page=10']
  cache.mount(list, '/resources/articles?fields=product_name')
  cache.mount(tab, '/resources/articles/records/1/relations/topics?per_page=10')
  const lists = gets('/resources/articles?')
  const tabs = gets('/resources/articles/records/1/relations/topics')
  // A product write: articles' via column depends on products (the manifest's `depends_on`).
  cache.afterWrite('products')
  await sleep(50)
  assert.equal(gets('/resources/articles?') - lists, 1, 'the articles list refetches after a product write')
  assert.equal(gets('/resources/articles/records/1/relations/topics') - tabs, 1, 'and so does its topics tab')
  // A topic write refreshes the topics tab; a write to the parent's own resource does too.
  cache.afterWrite('topics')
  await sleep(50)
  assert.equal(gets('/resources/articles/records/1/relations/topics') - tabs, 2)
  cache.afterWrite('articles')
  await sleep(50)
  assert.equal(gets('/resources/articles/records/1/relations/topics') - tabs, 3, 'RESOURCE_KINDS covers relation views')
  // A resource nothing depends on refreshes no articles view.
  const before = gets('/resources/articles')
  cache.afterWrite('nothing-depends-on-this')
  await sleep(50)
  assert.equal(gets('/resources/articles'), before)
})

test('the latest panel is a fixed-height one-row card reading the child list with the template filled in [trim-2]', async () => {
  let comments = [{ id: 9, text: 'Newest comment', article_id: 1 }]
  const app = await mount('/resources/articles/records/1', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/comments')) return { body: { data: comments, page: 1, per_page: 1, total: null, has_more: true, has_more_exact: true, total_exact: false, labels: {} }, delay: 120 }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  }, { settle: 90 })
  assert.deepEqual(app.$$('[role=tab]').map((tab) => tab.textContent), ['Details', 'Comments', 'Topics', 'Activity'], 'a panel is not a tab')
  const panel = app.$('[data-latest="latest.comments.article_id"]')
  assert.ok(panel, 'the panel is on Details')
  const height = panel.className
  assert.match(height, /\bh-(\d|\[)/, 'a fixed height')
  assert.ok(panel.querySelector('[data-pending] .skeleton'), 'its placeholder row is a pending region')
  const asked = () => app.calls.find((call) => call.path.startsWith('/resources/comments'))
  await waitFor(asked)
  assert.equal(asked()?.path, '/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1&sort=-id&per_page=1&fields=text%2Cid')
  await waitFor(() => /Newest comment/.test(panel.textContent))
  assert.match(panel.textContent, /Latest comment/)
  assert.match(panel.textContent, /Newest comment/)
  assert.equal(panel.className, height, 'the same box before and after its row')
  assert.equal(panel.querySelectorAll('tbody tr').length, 1)
  comments = []
  cacheApi(app).afterWrite('comments')
  await sleep(300)
  assert.match(app.$('[data-latest="latest.comments.article_id"]').textContent, /No comments you can see/)
})

test('chips for a field-mode many field on detail: labels from the sidecar, else the key; truncated says "and more"', async () => {
  const app = await mount('/resources/articles/records/1', m16Manifest(), (method, path) => {
    if (path === '/resources/articles/records/1') return m16Record({}, { truncated: ['tags'] })
    return incidental(method, path)
  })
  const chips = app.$('dd [data-chips]')
  assert.ok(chips, 'the many field renders as chips')
  assert.deepEqual([...chips.querySelectorAll('[data-chip]')].map((chip) => chip.textContent), ['rust', '7'])
  assert.match(chips.textContent, /and more/)
  assert.match(chips.className, /overflow-hidden/)
  assert.match(chips.className, /flex-nowrap/)
})

test('chips on index stay on one line and fold the rest into "+N" [trim-3]', async () => {
  const app = await mount('/resources/articles', m16Manifest(), () => ({
    body: { data: [m16Article({ tags: [1, 2, 3, 4, 5] })], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: { tags: { 1: 'one', 2: 'two' } }, truncated: { 1: ['tags'] } },
  }))
  const chips = app.$('main tbody [data-chips]')
  assert.ok(chips, 'index chips')
  assert.match(chips.className, /overflow-hidden/)
  assert.match(chips.className, /flex-nowrap/)
  assert.deepEqual([...chips.querySelectorAll('[data-chip]')].map((chip) => chip.textContent), ['one', 'two', '3'])
  assert.match(chips.textContent, /\+2/)
  assert.match(chips.textContent, /and more/)
})

test('a one-hop via cell links to its target from the FK, even with the FK column hidden; null and two-hop cells don\'t link', async () => {
  const app = await mount('/resources/articles', m16Manifest(), () => ({
    body: { data: [m16Article(), m16Article({ id: 2, title: 'Second', product_id: null, product_name: null, supplier_name: null })], page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {} },
  }))
  const request = app.calls.find((call) => isRows(call.path)).path
  const fields = new URLSearchParams(request.split('?')[1]).get('fields').split(',')
  assert.ok(fields.includes('product_name') && fields.includes('product_id'), `the FK is asked for: ${fields}`)
  const headers = app.$$('thead th').map((th) => th.textContent.trim())
  assert.ok(!headers.includes('product_id'), 'the FK column itself stays hidden')
  const [first, second] = app.$$('main tbody tr')
  const link = [...first.querySelectorAll('a')].find((anchor) => anchor.textContent === 'Mug')
  assert.ok(link, 'the via cell links')
  assert.equal(link.getAttribute('href'), '/admin/resources/products/records/5')
  assert.equal([...first.querySelectorAll('a')].some((anchor) => anchor.textContent === 'Acme'), false, 'a two-hop cell doesn\'t link')
  assert.equal([...second.querySelectorAll('a')].some((anchor) => anchor.getAttribute('href')?.includes('/products/')), false, 'a null cell doesn\'t link')
})

test('Attach on a many tab uses purpose=attach, sends @attach, and a 202 shows "Request sent"', async () => {
  const rows = [{ id: 1, name: 'One' }]
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 5, label: 'Five' }] } }
    if (method === 'POST' && path === '/resources/articles/actions/@attach.topics') return { status: 202, body: awaiting('a1') }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  await app.click(app.button('Attach'))
  await sleep(300)
  const options = app.calls.find((call) => call.path.startsWith('/resources/articles/options'))
  const params = new URLSearchParams(options.path.split('?')[1])
  assert.equal(params.get('field'), 'topics')
  assert.equal(params.get('purpose'), 'attach')
  const select = app.$('main select')
  select.value = '5'
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(200)
  const write = app.writes().at(-1)
  assert.equal(write.path, '/resources/articles/actions/@attach.topics')
  assert.deepEqual(write.body, { target_ids: ['1'], input: { ids: [5] } })
  assert.ok(toastTexts(app).some((text) => /Request sent/.test(text)), 'a 202 shows the request note')
})

test('an Attach that lands after the panel changed says so, and why it was refused', async () => {
  const replies = [
    [{ status: 202, body: awaiting('a1') }, /Request sent/],
    [{ body: completed({ result: { attached: [5], detached: [], unchanged: [] }, message: 'Attached Five.' }) }, /Done/],
    [{ status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }, /Not now\./],
  ]
  for (const [reply, says] of replies) {
    const rows = [{ id: 1, name: 'One' }]
    const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
      if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 5, label: 'Five' }] } }
      if (method === 'POST') return { delay: 200, ...reply }
      if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
      if (path === '/resources/articles/records/1') return editableRecord()
      return incidental(method, path)
    })
    await app.click(app.button('Attach'))
    await waitFor(() => app.$('main select option[value="5"]'))
    const select = app.$('main select')
    select.value = '5'
    select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
    await waitFor(() => app.writes().length)
    app.dom.window.__backroomCache.setRevision('"other"')
    await waitFor(() => toastTexts(app).some((text) => says.test(text)))
    assert.ok(!toastTexts(app).some((text) => /Five/.test(text)), 'not the words read under the old rights')
  }
})

test('a relation change that waits asks for a reason first; one that doesn\'t runs in one step', async () => {
  const rows = [{ id: 1, name: 'One' }]
  const tab = (rule) => mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 5, label: 'Five' }] } }
    if (method === 'POST') return rule ? { status: 202, body: awaiting('a1') } : { body: completed({ result: { attached: [5], detached: [], unchanged: [] }, message: 'Attached.' }) }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord({}, { approval: rule })
    return incidental(method, path)
  })
  const attach = async (app) => {
    await app.click(app.button('Attach'))
    await sleep(300)
    const select = app.$('main select')
    select.value = '5'
    select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
    await sleep(200)
  }
  const detach = async (app) => {
    await app.click(app.$('main tbody button[aria-label="Open row menu"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Detach'))
  }
  const button = (app, text) => [...app.$('[role=dialog]').querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === text)

  // No rule: both run at once.
  const open = await tab(null)
  await attach(open)
  assert.deepEqual(open.writes().at(-1).body, { target_ids: ['1'], input: { ids: [5] } })
  await detach(open)
  await sleep(100)
  assert.deepEqual(open.writes().at(-1).body, { target_ids: ['1'], input: { ids: [1] } })

  // A rule: both wait.
  const all = await tab({ by: ['admin'], ttl_seconds: 3600 })
  await attach(all)
  assert.match(all.$('[role=dialog]').textContent, /Attaching waits for approval/)
  await all.click(button(all, 'Cancel'))
  assert.deepEqual(all.writes(), [])
  await detach(all)
  assert.match(all.$('[role=dialog]').textContent, /Detaching waits for approval.*Needs approval from Admin/s)
  await all.type(all.$('[role=dialog] textarea'), 'Wrong topic.')
  await all.click(button(all, 'Request approval'))
  await sleep(100)
  assert.deepEqual(all.writes().at(-1).body, { target_ids: ['1'], input: { ids: [1] }, reason: 'Wrong topic.' })
  assert.ok(toastTexts(all).some((text) => /Request sent.*View request/.test(text)), toastTexts(all).join(' | '))
  await detach(all)
  await all.click(button(all, 'Request approval'))
  await sleep(100)
  assert.deepEqual(all.writes().at(-1).body, { target_ids: ['1'], input: { ids: [1] } }, 'a reason is optional')
})

test('Attach and Detach follow the per-parent affordances', async () => {
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage([{ id: 1, name: 'One' }], { row_actions: { 1: {} } })
    if (path === '/resources/articles/records/1') return editableRecord({}, { can_attach: false, can_detach: false })
    return incidental(method, path)
  })
  assert.match(app.$('main tbody').textContent, /One/)
  assert.equal(app.button('Attach'), undefined)
  assert.ok(app.$('main tbody button[aria-label="Open row menu"]') === null)
})

test('Detach is offered only on rows whose row_actions name it, and detached: [] shows "Nothing changed"', async () => {
  const rows = [{ id: 1, name: 'One' }, { id: 2, name: 'Two' }]
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/@detach.topics') return { body: completed({ result: { attached: [], detached: [], unchanged: 1 }, message: 'Nothing changed.' }) }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  const [first, second] = app.$$('main tbody tr')
  assert.ok(second.querySelector('button[aria-label="Open row menu"]') === null, 'no Detach on an ineligible row')
  await app.click(first.querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Detach'))
  const write = app.writes().at(-1)
  assert.equal(write.path, '/resources/articles/actions/@detach.topics')
  assert.deepEqual(write.body, { target_ids: ['1'], input: { ids: [1] } })
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1', 'the menu click opens no record')
  assert.ok(toastTexts(app).some((text) => /Nothing changed/.test(text)))
})

test('a refused relation write shows its own error and revalidates the resource', async () => {
  const rows = [{ id: 1, name: 'One' }]
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (method === 'POST') return { status: 403, body: { error: { code: 'forbidden', message: 'You can\'t detach these.' } } }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith('/resources/articles/records/1')).length
  const before = reads()
  await app.click(app.$('main tbody button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Detach'))
  await sleep(100)
  assert.ok(toastTexts(app).some((text) => /You can't detach these\./.test(text)), 'the write\'s own error')
  assert.ok(reads() > before, 'the record and its tab check again in place')
})

// --- Relation record regressions -----------------------------------------------------------------

test('a committed relation write whose reply lists no keys shows the server\'s message, never "Nothing changed"', async () => {
  const rows = [{ id: 1, name: 'One' }]
  // A committed @attach / @detach whose reply couldn't be projected answers a success with every key list empty.
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/@detach.topics') return { body: completed({ result: { attached: [], detached: [], unchanged: [] }, message: 'Saved the changes to Topics.' }) }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  await app.click(app.$('main tbody button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Detach'))
  await sleep(30)
  assert.equal(app.writes().length, 1, 'the detach was sent')
  const texts = toastTexts(app)
  assert.ok(texts.some((text) => /Saved the changes to Topics\./.test(text)), `the server's message: ${texts.join(' | ')}`)
  assert.equal(texts.some((text) => /Nothing changed/.test(text)), false, 'not "Nothing changed"')
})

test('record links are anchors in the row menu; an external one opens in a new tab', async () => {
  const app = await mount('/resources/articles', m17LinkSchema(), (method, path) =>
    isRows(path) ? { body: { data: [{ id: 1, title: 'A' }, { id: 2, title: 'B' }], page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {}, links: { 1: { '@shop': m17Shop, '@orders': m17Orders, '@audit_trail': m17Orders } } } } : incidental(method, path))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const anchors = app.$$('[role=menu] a[role=menuitem]')
  assert.deepEqual(anchors.map((anchor) => anchor.textContent), ['View in shop', 'Customer orders'], 'row links only, in the manifest\'s order')
  assert.equal(anchors[0].getAttribute('href'), 'https://shop.example/a')
  assert.equal(anchors[0].getAttribute('target'), '_blank')
  assert.equal(anchors[0].getAttribute('rel'), 'noopener noreferrer')
  assert.equal(anchors[1].getAttribute('href'), '/admin/resources/orders?customer=1', 'an SPA link is the router\'s anchor')
  assert.equal(anchors[1].getAttribute('target'), null)
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)
  await app.click(app.$$('tbody tr')[1].querySelector('button[aria-label="Open row menu"]'))
  assert.equal(app.$$('[role=menu] a[role=menuitem]').length, 0, 'a record whose links are None has none')
})

test('buttonSlots reserves "⋯" for a non-primary detail record link, so the header keeps its boxes', async () => {
  const schema = m17LinkSchema()
  schema.resources[0].capabilities = { ...schema.resources[0].capabilities, update: false, delete: false }
  schema.resources[0].abilities = { ...schema.resources[0].abilities, update: false, delete: false }
  schema.resources[0].record_links = [{ name: 'audit_trail', label: 'Audit trail', placement: ['detail'], primary: false }]
  const slow = await mount('/resources/articles/records/1', schema, () => ({ body: { data: { id: 1, title: 'A' }, version: 'v1', labels: {}, actions: RECORD_ACTIONS }, delay: 2000 }), { settle: 150 })
  const boxes = slow.$$('[data-record-actions] .skeleton')
  assert.equal(boxes.length, 1, 'the "⋯" box')
  assert.match(boxes[0].className, /h-8 w-8/)
  const app = await mount('/resources/articles/records/1', schema, (method, path) =>
    path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'A' }, version: 'v1', links: { 1: { '@audit_trail': m17Orders } }, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  assert.ok(app.$('[data-record-actions] button[aria-label="More"]'), 'the loaded header has the "⋯" its placeholder reserved')
})

test('a "⋯" the manifest reserves keeps its box when the record has no link to put in it', async () => {
  const schema = m17LinkSchema()
  schema.resources[0].capabilities = { ...schema.resources[0].capabilities, delete: false }
  schema.resources[0].abilities = { ...schema.resources[0].abilities, delete: false }
  schema.resources[0].record_links = [{ name: 'audit_trail', label: 'Audit trail', placement: ['detail'], primary: false }]
  const app = await mount('/resources/articles/records/1', schema, (method, path) =>
    path === '/resources/articles/records/1' ? { body: { data: { id: 1, title: 'A' }, version: 'v1', links: {}, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const actions = app.$('[data-record-actions]')
  assert.ok(actions.querySelector('button[aria-label="More"]') === null, 'nothing to put in "⋯"')
  const kept = actions.querySelector('[data-more-slot]')
  assert.ok(kept, 'its box is kept, so Edit does not move')
  assert.match(kept.className, /h-8 w-8/)
  assert.equal(kept.getAttribute('aria-hidden'), 'true')
})

test("history entries of another panel in the same tab aren't this panel's", async () => {
  const other = await mount('/', m10Manifest(), incidental, {
    bootstrap: { panel: 'support' },
    before: (window) => window.history.replaceState({ backroomIndex: 5, backroomPanel: 'main' }, ''),
  })
  assert.deepEqual(other.dom.window.history.state, { backroomIndex: 0, backroomPanel: 'support' })

  const same = await mount('/', m10Manifest(), incidental, {
    bootstrap: { panel: 'support' },
    before: (window) => window.history.replaceState({ backroomIndex: 5, backroomPanel: 'support' }, ''),
  })
  assert.equal(same.dom.window.history.state.backroomIndex, 5)

  // An entry from before panels has no panel: it is main's.
  const legacy = await mount('/', m10Manifest(), incidental, {
    before: (window) => window.history.replaceState({ backroomIndex: 3 }, ''),
  })
  assert.deepEqual(legacy.dom.window.history.state, { backroomIndex: 3, backroomPanel: 'main' })
})

const m28aVia = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
    field('product_id', { type: ['integer', 'null'] }, { kind: 'integer', show_in_list: true }),
    field('order_status', { type: ['string', 'null'] }, { kind: 'string', read_only: true, writable: false, show_in_list: true, via: { resource: 'products', field: 'product_id', hops: 1 }, display: { type: 'badge', tones: [['paid', 'positive']] } }),
    field('product_photo', { type: ['string', 'null'] }, { kind: 'string', read_only: true, writable: false, show_in_list: true, via: { resource: 'products', field: 'product_id', hops: 1 }, display: { type: 'image_url' } }),
  ] })
  schema.resources.push(resourceEntry({ ...schema.resources[0], slug: 'products', label: 'Product', plural_label: 'Products' }))
  return schema
}

test('a via field keeps its display inside its link, on the list and the record', async () => {
  const row = { id: 1, product_id: 7, order_status: 'paid', product_photo: 'https://images.example.com/p.png' }
  const list = await mount('/resources/articles', m28aVia(), (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles') ? { body: { data: [row], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path)))
  const badgeLink = list.$$('main a').find((link) => link.getAttribute('href') === '/admin/resources/products/records/7' && link.textContent === 'paid')
  assert.ok(badgeLink, 'linked to the target record')
  assert.match(badgeLink.querySelector('span').className, /text-positive/, 'still a badge')
  const imageLink = list.$('main a img[data-image-url]')
  assert.ok(imageLink, 'still an image')
  assert.equal(imageLink.closest('a').getAttribute('href'), '/admin/resources/products/records/7')

  const record = await mount('/resources/articles/records/1', m28aVia(), () => recordReply(row))
  const preview = record.$('main a img[data-image-url]')
  assert.ok(preview, 'a preview on the record, inside the link')
  assert.match(preview.className, /max-w-\[320px\]/)
})

test('the record keeps displays and hints on long text, JSON code and links', async () => {
  const long = Array.from({ length: 12 }, (_, line) => `"line${line}": ${line},`).join('\n')
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('payload', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'code' }, hints: { code_lang: 'json' } }),
    field('notes', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' }, hints: { copyable: true } }),
    field('blob', { type: ['object', 'null'] }, { kind: 'raw_json', display: { type: 'code' }, hints: { code_lang: 'json' } }),
    field('order_number', { type: 'string', title: 'Order number' }, { kind: 'string', hints: { copyable: true } }),
    field('ref', { type: 'string' }, { kind: 'string', hints: { truncate: 4 } }),
  ] })
  const record = { id: 1, payload: long, notes: '**Bold** note', blob: { a: [1, 2] }, order_number: 'A-1', ref: 'ABCDEFGH' }
  const reply = { ...recordReply(record) }
  reply.body = { ...reply.body, links: { 1: { ref: { href: 'https://example.com/ref', external: true, spa: null } } } }
  const app = await mount('/resources/articles/records/1', schema, () => reply)
  const payload = app.$('[data-code-lang=json] code')
  assert.ok(payload, 'a long code text is still code')
  assert.equal(payload.textContent, long)
  assert.ok(app.$('[data-markdown] strong'), 'Markdown renders')
  assert.ok(app.$$('button[data-copy]').some((button) => button.getAttribute('aria-label') === 'Copy notes'), 'and keeps its copy button')
  const blob = app.$$('code[data-lang=json]').find((code) => code.textContent.includes('"a"'))
  assert.ok(blob, 'a JSON column with `.code()` shows as code')
  assert.ok(app.$$('button[data-copy]').some((button) => button.getAttribute('aria-label') === 'Copy Order number'), 'the copy button says the field\'s title')
  const ref = app.$$('main a').find((link) => link.getAttribute('href') === 'https://example.com/ref')
  assert.match(ref.textContent, /^ABCD…/)
  assert.equal(ref.title || ref.querySelector('[title]')?.title, 'ABCDEFGH', 'a cut link keeps the whole value as its title')
})

test('the copy button names a translated title once', async () => {
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Notes: 'Ref', Ref: 'Wrong' } }
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('notes', { type: 'string' }, { kind: 'string', hints: { copyable: true } }),
  ] })
  schema.resources[0].fields = schema.resources[0].fields.map((entry) => (entry['x-admin'].name === 'notes' ? { ...entry, title: 'Notes' } : entry))
  const app = await mount('/resources/articles/records/1', schema, (method, path) => (shellRead(method, path) ? incidental(method, path) : path === '/admin/lang/ru.test.json' ? { body: catalog } : recordReply({ id: 1, notes: 'x' })), { bootstrap: ruBootstrap })
  const labels = app.$$('button[data-copy]').map((button) => button.getAttribute('aria-label'))
  assert.ok(labels.some((label) => /Ref/.test(label)), labels.join(', '))
  assert.ok(!labels.some((label) => /Wrong/.test(label)), labels.join(', '))
})

test('filtered and morph tabs and a filtered latest panel read through the tab route, without a child-list link or "New"', async () => {
  const schema = m16Manifest()
  schema.resources[0].related = [
    relatedList({ key: 'related.comments.article_id', tab: 'comments', kind: 'has_many', resource: 'comments', field: 'article_id', label: 'Comments', columns: null }),
    relatedList({ key: 'tab.open', tab: 'open', kind: 'has_many', via_tab: true, resource: 'comments', field: 'article_id', label: 'Open comments', columns: null }),
    relatedList({ key: 'tab.newest-open', tab: 'newest-open', kind: 'latest', via_tab: true, sort: '-id', resource: 'comments', field: 'article_id', label: 'Newest open', columns: null }),
  ]
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (path.includes('/tabs/') || path.startsWith('/resources/comments')) return { body: { data: [{ id: 9, text: 'Open one', article_id: 1 }], page: 1, per_page: 10, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  })
  await sleep(100)
  const latest = app.calls.find((call) => call.path.includes('/tabs/newest-open')).path
  assert.equal(latest, '/resources/articles/records/1/tabs/newest-open?sort=-id&per_page=1&fields=text%2Cid')
  assert.match(app.$('[data-latest="tab.newest-open"]').textContent, /Open one/)
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Open comments'))
  await sleep(100)
  const tab = app.calls.find((call) => call.path.includes('/tabs/open?')).path
  assert.match(tab, /^\/resources\/articles\/records\/1\/tabs\/open\?per_page=10/)
  assert.ok(!tab.includes('filter'), 'the route binds the parent itself')
  assert.ok(!app.$$('a').some((link) => link.textContent === 'View all'), 'no child-list link')
  assert.ok(!app.button('New comment'), 'no "New"')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Comments'))
  await sleep(100)
  assert.ok(app.calls.some((call) => call.path.startsWith('/resources/comments?filter%5Barticle_id%5D%5Beq%5D=1')), 'a plain tab keeps the child list')
})

test('a through tab reads the tab route, keeps its column to the intermediate and says what it goes through', async () => {
  const schema = m16Manifest()
  schema.resources[0].related = [
    relatedList({ key: 'tab.via', tab: 'via', kind: 'through', via_tab: true, through: 'articles', resource: 'comments', field: 'article_id', label: 'Reached comments', columns: null }),
  ]
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (path.includes('/tabs/')) return { body: { data: [{ id: 9, text: 'Through one', article_id: 4 }], page: 1, per_page: 10, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: { article_id: { 4: 'Fourth' } } } }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  })
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Reached comments'))
  await sleep(100)
  const tab = app.calls.find((call) => call.path.includes('/tabs/via?')).path
  assert.ok(tab.startsWith('/resources/articles/records/1/tabs/via?per_page=10'), tab)
  assert.ok(!tab.includes('filter'), 'the route binds the parent itself')
  const card = app.$$('main p').find((line) => line.textContent.startsWith('Reached comments'))
  assert.match(card.textContent, /via articles/)
  assert.match(app.$('main table tbody').textContent, /Fourth/, 'the column to the intermediate stays')
  assert.ok(!app.$$('a').some((link) => link.textContent === 'View all'), 'no child-list link')
  assert.ok(!app.button('New comment'), 'no "New"')
})

test('a belongs-to link peeks at its record in a read-only sheet, without opening the row; a 404 shows the empty state', async () => {
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { body: { data: { id: 3, name: 'Utrecht' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : null))
  // The rows can land just after the mount settles on a busy machine.
  await m32Until(() => cityLink(app))
  const peek = cityLink(app).parentElement.querySelector('[data-peek]')
  assert.equal(peek.getAttribute('aria-label'), 'Preview Utrecht')
  await app.click(peek)
  const sheet = app.$('[role=dialog] [data-peek-sheet]')
  assert.ok(sheet, 'the sheet')
  assert.match(sheet.textContent, /name/)
  assert.match(sheet.textContent, /Utrecht/)
  assert.equal(app.$('[role=dialog]').querySelectorAll('button').length, 1, 'read-only: only its close button')
  await app.click(app.$('[role=dialog] [data-peek-sheet]'))
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'a click in the sheet never opens the row')
  app.$('[role=dialog] button[aria-label="Close"]').click()
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === null)

  const other = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { status: 404, body: { error: { code: 'not_found', message: 'Not found' } } } : null))
  await other.click(cityLink(other).parentElement.querySelector('[data-peek]'))
  assert.match(other.$('[role=dialog]').textContent, /This record isn't available/)
})

test('hover-then-click reads the record once; leaving early reads nothing; focus arms too', async () => {
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? city : null), { before: fine })
  const link = cityLink(app)
  link.dispatchEvent(new app.dom.window.MouseEvent('pointerover', { bubbles: true }))
  await sleep(20)
  link.dispatchEvent(new app.dom.window.MouseEvent('pointerout', { bubbles: true }))
  await sleep(120)
  assert.equal(cityReads(app), 0, 'left before 65 ms')
  await hover(app, link)
  assert.equal(cityReads(app), 1, 'the hover preloads the record')
  assert.ok(app.$('[data-progress]')?.dataset.active ?? null === null, 'no progress bar')
  await app.click(link)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/cities/records/3')
  assert.equal(cityReads(app), 1, 'the click adopts it')
  assert.match(app.$('main').textContent, /Utrecht/)

  const focused = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { ...city, delay: 150 } : null), { before: fine })
  cityLink(focused).focus()
  await sleep(100)
  assert.equal(cityReads(focused), 1, 'focus preloads')
  await focused.click(cityLink(focused))
  await sleep(150)
  assert.equal(cityReads(focused), 1, 'the click joins the request in flight')
  assert.match(focused.$('main').textContent, /Utrecht/)
})

test('nav links open in a new tab by their flag, falling back to external', async () => {
  const nav = [
    { label: 'Status', group: null, icon: null, href: 'https://status.example.com', external: true, spa: null, new_tab: true },
    { label: 'Sso', group: null, icon: null, href: 'https://sso.example.com', external: true, spa: null, new_tab: false },
    { label: 'Report', group: null, icon: null, href: '/reports/q3.pdf', external: false, spa: null, new_tab: true },
    { label: 'Horizon', group: null, icon: null, href: '/horizon', external: false, spa: null, new_tab: false },
  ]
  const app = await mount('/', linkManifest(nav), incidental)
  const link = (text) => app.$$('aside nav a').find((anchor) => anchor.textContent.trim() === text)
  const target = (text) => [link(text).getAttribute('target'), link(text).getAttribute('rel'), link(text).querySelectorAll('svg').length]
  assert.deepEqual(target('Status'), ['_blank', 'noopener noreferrer', 2], 'new tab, with the hint')
  assert.deepEqual(target('Sso'), [null, null, 1], 'an external link kept in this tab has no hint')
  assert.deepEqual(target('Report'), ['_blank', 'noopener noreferrer', 2], 'a path can open in a new tab')
  assert.deepEqual(target('Horizon'), [null, null, 1])
})

test('a group trigger shows one dot in its most severe badge tone, and says how many need attention', async () => {
  const app = await mount('/', m31Manifest(), m31Api())
  const shop = m31Trigger(app, 'Shop')
  const dot = shop.querySelector('[data-dot]')
  assert.equal(dot.getAttribute('data-dot'), 'critical', 'critical beats an untoned (warning) badge')
  assert.equal(dot.getAttribute('aria-hidden'), 'true')
  assert.equal(shop.querySelector('.sr-only').textContent, '2 need attention')
  // The hidden count is its own word in the button's name.
  assert.equal(shop.textContent, 'Shop 2 need attention')
  const ops = m31Trigger(app, 'Ops')
  assert.equal(ops.querySelector('[data-dot]').getAttribute('data-dot'), 'warning', 'an untoned badge ranks as warning')
  assert.equal(ops.querySelector('.sr-only').textContent, '1 needs attention')
  assert.ok(m31Trigger(app, 'Governance').querySelector('[data-dot]') === null, 'no badges, no dot')
  assert.ok(m31Trigger(app, 'Governance').querySelector('.sr-only') === null)
})

test('craft: a menu near the window\'s bottom opens upward and scrolls inside the window', async () => {
  const app = await mount('/resources/articles/records/1', m17LinkSchema(), (method, path) =>
    path === '/resources/articles/records/1' ? { body: record({ id: 1, title: 'A' }, { links: { 1: { '@shop': m17Shop, '@audit_trail': m17Orders } } }) } : incidental(method, path), { before: atRect(LOW) })
  await app.click(app.$('[data-record-actions] button[aria-label="More"]'))
  const menu = app.$('[role=menu]')
  assert.ok(menu.style.bottom, 'above its trigger')
  assert.equal(menu.style.maxHeight, '588px', 'no taller than the room above it')
  assert.match(menu.className, /overflow-y-auto/)
})

test('craft: the peek sheet leads with filled fields and links on to the whole record', async () => {
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { body: { data: { id: 3, name: 'Utrecht' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } } : null))
  await m32Until(() => cityLink(app))
  await app.click(cityLink(app).parentElement.querySelector('[data-peek]'))
  const open = app.$('[role=dialog] [data-peek-open]')
  assert.equal(open.getAttribute('href'), '/admin/resources/cities/records/3')
  assert.equal(open.textContent, 'Open record')
  await app.click(open)
  await sleep(50)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/cities/records/3')
  assert.ok(app.$('[role=dialog] [data-peek-sheet]') === null, 'the navigation closes the sheet')
})

test('an empty value shows the field\'s empty label, in a via column and on the record too', async () => {
  const app = await mount('/resources/articles', manifest({ fields: dx2Fields() }), () => listPage(dx2Rows()))
  const second = app.$$('tbody tr')[1].querySelectorAll('td')
  assert.equal(second[5].textContent, 'Unassigned')
  assert.ok(second[5].querySelector('[data-empty-label]'))
  assert.equal(second[6].textContent, 'Guest', 'a via column')
  assert.ok(second[6].querySelector('a') === null, 'no link to a record that isn\'t there')
  assert.equal(second[7].textContent, '—', 'no label: the dash')
  const first = app.$$('tbody tr')[0].querySelectorAll('td')
  assert.equal(first[5].textContent, 'Ann', 'a value shows as itself')
  assert.equal(first[6].querySelector('a')?.textContent, 'Bo')

  const record = await mount('/resources/articles/records/2', manifest({ fields: dx2Fields() }), () => recordReply(dx2Rows()[1]))
  const text = record.$('main').textContent
  assert.match(text, /Unassigned/)
  assert.match(text, /Guest/)
  assert.match(text, /Hidden/)
  assert.match(text, /Sold out/)
})

test('compact related tabs search and sort, and only the server supplies View all', async () => {
  const schema = m9Manifest()
  const comments = schema.resources[1]
  Object.assign(comments.fields[1]['x-admin'], { sortable: true, searchable: true })
  schema.resources[0].related = [relatedList({ key: 'tab.notes', tab: 'notes', kind: 'morph', via_tab: true, resource: 'comments', field: 'article_id', label: 'Notes', columns: ['text'], view_all: 'filter[type][eq]=story&filter[article_id][eq]={key}' })]
  const app = await mount('/resources/articles/records/1?tab=tab.notes', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('/tabs/notes')) return { body: { data: [{ id: 2, text: 'Here' }], page: 1, per_page: 10, total: 1, total_exact: true, has_more: false, has_more_exact: true, labels: {} } }
    return recordReply()
  })
  const link = app.$$('a').find((a) => a.textContent.startsWith('View all'))
  assert.equal(new URL(link.href).searchParams.get('filter[type][eq]'), 'story')
  assert.equal(new URL(link.href).searchParams.get('filter[article_id][eq]'), '1')
  const search = app.$('main input[type=search]')
  await tabTo(app, search)
  await app.type(search, 'here')
  search.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  await sleep(180)
  const sort = app.$('main th button')
  await enterOn(app, sort)
  assert.ok(app.dom.window.document.activeElement === sort)
  assert.match(app.calls.filter((c) => c.path.includes('/tabs/notes')).at(-1).path, /q=here&sort=text/)
  assert.equal(app.$('main th').getAttribute('aria-sort'), 'ascending')
})

for (const board of [false, true]) {
  test(`compact ${board ? 'board' : 'related'} rows keep a keyboard link for plain text, empty, icon, relation and no columns`, async () => {
    for (const columns of [['note'], ['flag'], ['article_id'], []]) {
      const schema = m9Manifest()
      const comments = schema.resources[1]
      comments.fields.push(field('note', { type: 'string' }, { kind: 'string' }))
      comments.fields.push(field('flag', { type: 'boolean' }, { kind: 'bool' }))
      const list = schema.resources[0].related[0]
      list.columns = columns
      delete list.view_all
      const entry = { id: 'notes', label: 'Notes', resource: 'comments', per_page: 5, query: '', search: false, columns }
      const app = await mount(board ? '/' : '/resources/articles/records/1?tab=' + list.key, board ? withDashboard(schema, [], { resource_lists: [entry] }) : schema, (method, path) => {
        if (shellRead(method, path)) return incidental(method, path)
        if (!path.startsWith('/resources/comments')) return recordReply()
        const data = ['Words', '', '  '].map((note, i) => ({ id: i + 1, note, flag: false, text: 'Comment ' + i, article_id: 1 }))
        return { body: { data, page: 1, per_page: 5, total: 3, total_exact: true, has_more: false, has_more_exact: true, labels: { article_id: { 1: 'Story' } } } }
      })
      const rows = app.$$('main tbody tr')
      assert.equal(rows.length, 3)
      if (!board) assert.ok(!app.$$('a').some((a) => a.textContent.startsWith('View all')))
      for (const [i, row] of rows.entries()) {
        const link = row.querySelector('a')
        assert.equal(link.getAttribute('href'), '/admin/resources/comments/records/' + (i + 1))
        if (columns[0] === 'note' && !i) assert.equal(link.textContent, 'Words')
        else {
          assert.equal(link.textContent, '#' + (i + 1))
          assert.equal(link.getAttribute('aria-label'), 'Open Comment ' + i)
        }
        assert.ok(!row.querySelector('a a'))
        if (columns[0] === 'article_id') assert.equal(row.querySelectorAll('a')[1]?.textContent, 'Story')
      }
    }
  })
}

test('a restore dismissed before it answers leaves the person where they went', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', trashSchema(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/@restore') return { body: completed({ message: 'Restored.' }), delay: 600 }
    if (path.startsWith('/resources/articles/records/1')) return trashedReply()
    return incidental(method, path)
  })
  await app.click(app.button('Restore'))
  dialogButton(app, 'Restore').click()
  await sleep(50)
  dialogButton(app, 'Cancel')?.click()
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(50)
  go(app, 'Dashboard')
  await sleep(900)
  assert.doesNotMatch(app.dom.window.location.pathname, /records/, app.dom.window.location.pathname)
  assert.ok(toastTexts(app).some((text) => /Restored\./.test(text)), 'they hear of it')
})

test('a record in the trash takes one run at a time, its dialog closed or not', async () => {
  const schema = trashSchema()
  schema.resources[0].actions.push(actionEntry({ name: '@force_delete', label: 'Purge', description: '', side_effect: 'destructive', target: 'records', placement: ['detail'], builtin: true }))
  const app = await mount('/resources/articles/records/1?trashed=1', schema, (method, path) => {
    if (method === 'POST') return { body: completed({ message: 'Restored.' }), delay: 500 }
    if (path.startsWith('/resources/articles/records/1')) return trashedReply()
    return incidental(method, path)
  })
  await app.click(app.button('Restore'))
  dialogButton(app, 'Restore').click()
  await sleep(30)
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.button('Purge').disabled, true)
})
