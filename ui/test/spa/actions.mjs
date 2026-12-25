// SPA tests: actions, dry runs, action uploads, artifacts and reveals.
import assert from 'node:assert/strict'
import { NO_ACTORS, RECORD_ACTIONS, inbox, incidental, mount, runView, shellRead, sleep, test } from './harness.mjs'
import { checkValue } from '../contract.mjs'
import { actionEntry, article, awaiting, cacheApi, completed, deleteFirstRow, dialogButton, dryRun, dryTargets, field, group, i18nCore, isRows, m10Manifest, m17Board, m17Choose, m17FileHints, m17FileSchema, m17Image, m17LinkSchema, m17Orders, m17PageApi, m17PageSchema, m17Shop, m27Item, m27PageAction, m27Slot, m29Choose, m29Import, m29List, m29OpenImport, m29Single, m29UploadCalls, m29Uploads, m9Manifest, manifest, offering, popTo, recordReply, resourceEntry, rows3, toastTexts, trashSchema, valueCard, waitFor, withAction } from './fixtures.mjs'

test('without actions or delete there is no ⋯ menu, and only admins see Activity', async () => {
  const app = await mount('/resources/articles/records/1', m9Manifest({ actor: { is_admin: false, roles: ['editor'] }, abilities: { create: false, update: true, delete: false }, actions: [] }), () => recordReply())
  assert.ok(app.$('button[aria-label="More"]') === null)
  assert.deepEqual(app.$$('[role=tab]').map((tab) => tab.textContent), ['Details', 'Comments'])
})

test('actions show where they are placed', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature']) } }))
  await app.click(app.$('header ~ * button[aria-label="More"], main button[aria-label="More"]'))
  assert.deepEqual(app.$$('[role=menuitem]').map((item) => item.textContent), ['Import feed', 'Export CSV', 'Export for re-import'])
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const rowItems = app.$$('[role=menuitem]').map((item) => item.textContent)
  assert.ok(rowItems.includes('Publish') && rowItems.includes('Feature') && !rowItems.includes('Purge'), rowItems.join('|'))
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  const bulk = app.$$('main button').map((button) => button.textContent)
  assert.ok(bulk.includes('Publish') && bulk.includes('Purge') && !bulk.includes('Feature'), bulk.join('|'))
})

test('gated and destructive actions say so', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature']) } }))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Feature'))
  let dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /Needs approval from Editor\. It runs as you once approved; the request expires in 1 hour\./)
  assert.ok([...dialog.querySelectorAll('button')].some((button) => button.textContent.trim() === 'Request approval'))
  dialog.querySelector('button[aria-label="Close"]')?.click()
  await app.click([...dialog.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel'))
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 1)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Purge'))
  dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /This can't be undone\./)
})

test('the record page offers its primary action first and explains a refusal', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), () => ({ body: { data: article(), labels: {}, version: 'v1', actions: { publish: 'Already published.', feature: null } } }))
  const header = app.$$('main button').map((button) => button.textContent)
  assert.ok(header.indexOf('Publish') >= 0 && header.indexOf('Publish') < header.indexOf('Edit'), header.join('|'))
  // A refused primary is a disabled button that carries the reason; it opens nothing.
  const publish = app.button('Publish')
  assert.equal(publish.disabled, true)
  assert.equal(publish.getAttribute('title'), 'Already published.')
  assert.equal(app.dom.window.document.getElementById(publish.getAttribute('aria-describedby'))?.textContent, 'Already published.')
  publish.click()
  await sleep(30)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.writes().length, 0)
  await app.click(app.$('button[aria-label="More"]'))
  assert.deepEqual(app.$$('[role=menuitem]').map((item) => item.textContent), ['Feature', 'Delete'])
})

test('a run with only something to say closes the dialog and says it once, in a toast', async () => {
  let ran = false
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) => {
    if (method === 'POST') {
      ran = true
      return { body: completed({ result: null, message: 'Published 1 article.', tone: 'positive', visit: null, download: null }) }
    }
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: ran ? 'Already published.' : null, feature: null } } }
  })
  toastTexts(app)
  await app.click(app.button('Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  await sleep(150)
  assert.ok(app.$('[role=dialog]') === null)
  assert.deepEqual(toastTexts(app), ['Published 1 article.'])
})

/** The toasts that say `text`: a result in the dialog is a status too. */
const outside = (app, text) => app.$$('[role=status]').filter((found) => !found.closest('[role=dialog]') && found.textContent.includes(text)).map((found) => found.textContent)

test('a run with something to read or take keeps the dialog, without a toast', async () => {
  const rest = {
    view: { view: { data: valueCard(3), records: {}, actors: NO_ACTORS } },
    download: { download: { name: 'list.csv', url: '/files/list.csv' } },
    open: { open: { href: 'https://shop.example.com/a', external: true, spa: null } },
  }
  for (const [what, more] of Object.entries(rest)) {
    const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
      method === 'POST' ? { body: completed({ message: 'Here it is.', ...more }) } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
    app.dom.window.open = () => null
    await app.click(app.button('Publish'))
    await app.click(dialogButton(app, 'Publish'))
    await sleep(150)
    assert.match(app.$('[role=dialog]')?.textContent ?? '', /Here it is\./, what)
    assert.deepEqual(outside(app, 'Here it is.'), [], what)
  }
})

const card = () => ({ view: { data: valueCard(3), records: {}, actors: NO_ACTORS } })

test('a result in the dialog has the tone the action gave it', async () => {
  for (const [tone, role] of [['critical', 'alert'], ['warning', 'status'], ['positive', 'status']]) {
    const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
      method === 'POST' ? { body: completed({ message: '3 failed.', tone, ...card() }) } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
    await app.click(app.button('Publish'))
    await app.click(dialogButton(app, 'Publish'))
    await sleep(150)
    const panel = app.$('[role=dialog] [data-tone]')
    assert.deepEqual([panel.dataset.tone, panel.getAttribute('role')], [tone, role])
    assert.match(panel.textContent, /3 failed\./)
  }
})

test('a result stays to be read when its action takes the record away', async () => {
  let ran = false
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (method === 'POST') {
      ran = true
      return { body: completed({ message: 'Archived.', ...card() }) }
    }
    if (!path.includes('/records/1')) return incidental(method, path)
    if (ran) return { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } }
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } }
  })
  await app.click(app.button('Publish'))
  const dialog = app.$('[role=dialog]')
  await app.click(dialogButton(app, 'Publish'))
  await waitFor(() => /Record not found/.test(app.dom.window.document.body.textContent))
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === dialog, 'the same dialog')
  assert.match(dialog.textContent, /Archived\./)
  await app.click(dialogButton(app, 'Close'))
  assert.ok(app.$('[role=dialog]') === null)
})

test('a run that lands after the panel changed closes its dialog and says so, without its data', async () => {
  const replies = [
    [{ body: completed({ message: 'Counted.', ...card() }) }, "Counted.The panel changed while it ran, so the rest of the result isn't shown"],
    [{ body: completed({ message: 'Published.' }) }, 'Published.'],
    [{ status: 202, body: awaiting('a1') }, 'Publish sent for approval'],
  ]
  for (const [reply, says] of replies) {
    const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
      method === 'POST' ? { delay: 200, ...reply } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
    await app.click(app.button('Publish'))
    dialogButton(app, 'Publish').click()
    await waitFor(() => app.writes().length)
    app.dom.window.__backroomCache.setRevision('"other"')
    await waitFor(() => outside(app, says).length)
    await waitFor(() => app.$('[role=dialog]') === null)
    assert.equal(app.writes().length, 1)
  }
})

test('the page shows what a run did, though the panel changed before it did it', async () => {
  let state = 'Draft'
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (method === 'POST') {
      setTimeout(() => (state = 'Published'), 200)
      return { delay: 300, body: completed({ message: 'Done.' }) }
    }
    if (!path.includes('/records/1')) return incidental(method, path)
    return { body: { data: article({ title: state }), labels: {}, version: 'v1', actions: { publish: null, feature: null } } }
  })
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await sleep(100)
  assert.match(app.$('h1').textContent, /Draft/, 'the page was read again before the run changed the record')
  await waitFor(() => /Published/.test(app.$('h1').textContent))
})

test('a run that lands after another read of the page was denied still says so', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (method === 'POST') return { delay: 250, body: completed({ message: 'Published.' }) }
    if (path.includes('/records/2')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    if (!path.includes('/records/1')) return incidental(method, path)
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } }
  })
  const cache = app.dom.window.__backroomCache
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  const before = cache.currentGeneration()
  await cache.load(['record', 'articles', '2'], '/resources/articles/records/2').catch(() => {})
  assert.ok(cache.currentGeneration() > before, 'the denial dropped what was read')
  await waitFor(() => outside(app, 'Published.').length)
  assert.ok(app.$('[role=dialog]') === null)
})

test('a run refused after the panel changed keeps its form and says why', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
    method === 'POST' ? { delay: 200, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => /Not now\./.test(app.$('[role=dialog]')?.textContent ?? ''))
})

test('a run refused after its dialog went says why', async () => {
  let there = true
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (method === 'POST') return { delay: 300, status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }
    if (!path.includes('/records/1')) return incidental(method, path)
    return there ? { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } } : { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } }
  })
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  there = false
  popTo(app, '/resources/articles')
  await waitFor(() => app.$('[role=dialog]') === null)
  await waitFor(() => toastTexts(app).some((text) => /Not now\./.test(text)))
})

test('a run that lands after a sign-out says nothing', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
    method === 'POST' ? { delay: 200, body: completed({ message: 'Published.' }) } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  app.dom.window.__backroomCache.forgetAll()
  await sleep(400)
  assert.deepEqual(outside(app, 'Published.'), [])
})

test('a form nobody sent goes with its record', async () => {
  let there = true
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (!path.includes('/records/1')) return incidental(method, path)
    if (!there) return { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } }
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } }
  })
  await app.click(app.button('Publish'))
  assert.ok(app.$('[role=dialog]'))
  there = false
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  await waitFor(() => /Record not found/.test(app.dom.window.document.body.textContent))
  assert.ok(app.$('[role=dialog]') === null)
})

test('a dialog closed before its result came says it in a toast', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) =>
    method === 'POST' ? { delay: 500, body: completed({ message: 'Counted.', ...card() }) } : { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null } } })
  await app.click(app.button('Publish'))
  dialogButton(app, 'Publish').click()
  await waitFor(() => app.writes().length)
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await waitFor(() => app.$('[role=dialog]') === null)
  await waitFor(() => outside(app, 'Counted.').length)
  assert.equal(outside(app, 'Counted.').length, 1)
  assert.ok(app.$('[role=dialog]') === null)
})

test('a result that refuses the action next does not replace what stays in the dialog', async () => {
  let ran = false
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method) => {
    if (method === 'POST') {
      ran = true
      return { body: completed({ message: null, outcomes: { completed: 0, rejected: [{ id: '1', reason_code: 'refused', reason: 'No title.' }], failed: [], not_attempted: [], truncated: false } }) }
    }
    return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: ran ? 'Already published.' : null, feature: null } } }
  })
  await app.click(app.button('Publish'))
  await app.click(dialogButton(app, 'Publish'))
  await sleep(150)
  assert.match(app.$('[role=dialog]').textContent, /1 skipped: No title\./)
  assert.doesNotMatch(app.$('[role=dialog]').textContent, /Can't publish/)
})

test('a selection locks the toolbar row\'s height, and the bulk bar never wraps', async () => {
  const before = (window) => Object.defineProperty(window.HTMLElement.prototype, 'offsetHeight', { configurable: true, get() { return this.dataset?.toolbar !== undefined ? 57 : 0 } })
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), { before })
  const row = () => app.$('[data-toolbar]')
  assert.ok(row(), 'the toolbar row renders for a resource with bulk actions')
  assert.equal(row().style.height, '')
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  assert.equal(row().style.height, '57px', 'the height is locked when the selection starts')
  assert.match(app.$('[data-bulk]').className, /flex-nowrap/)
  assert.match(app.$('[data-bulk]').className, /overflow-x-auto/)
  app.$$('tbody input[type=checkbox]')[1].click()
  await sleep(50)
  assert.equal(row().style.height, '57px', 'and stays locked')
  await app.click(app.button('Clear selection'))
  assert.equal(row().style.height, '', 'released when the selection clears')
})

test('a bulk action and a row delete clear the selection they used', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method) => {
    if (method === 'DELETE') return { status: 204, body: '' }
    if (method === 'POST') return { body: completed({ result: {}, message: 'Done.', tone: 'positive', visit: null, download: null }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const selected = () => app.$$('tbody input[type=checkbox]').filter((box) => box.checked).length
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  assert.equal(selected(), 1)
  await deleteFirstRow(app)
  await sleep(50)
  assert.equal(selected(), 0, 'the deleted row is no longer selected')
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  assert.equal(selected(), 0, 'the bulk action cleared the selection')
})

test('a write starts one badge request, and a record action one record request', async () => {
  const schema = m10Manifest()
  schema.resources[0].badge = { tone: 'warning', view: null }
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (path === '/badges') return { body: { data: { articles: { count: 1, exact: true, tone: 'warning', view: null, label: null } }, pages: {} } }
    if (method === 'POST') return { body: completed({ result: {}, message: 'Done.', tone: 'positive', visit: null, download: null }) }
    if (path === '/resources/articles/records/1') return recordReply()
    return incidental(method, path)
  })
  const count = (path) => app.calls.filter((call) => call.path === path).length
  const badges = count('/badges')
  const records = count('/resources/articles/records/1?with=pending')
  await app.click(app.button('Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  await sleep(100)
  assert.equal(count('/badges'), badges + 1, 'one badge request per write')
  assert.equal(count('/resources/articles/records/1?with=pending'), records + 1, 'one record request per record action')
})

test('Code and LongText action inputs, and an external open link', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false })] })
  schema.resources[0].actions = [actionEntry({
    name: 'check_import', label: 'Check import', description: '', side_effect: 'read_only', target: 'standalone', placement: ['index'],
    input_schema: { type: 'object', properties: { csv: { type: 'string', 'x-admin': { kind: 'code' } }, note: { type: ['string', 'null'], 'x-admin': { kind: 'text' } } }, required: ['csv'] },
  })]
  const opened = []
  const app = await mount('/resources/articles', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : method === 'POST'
      ? { body: completed({ message: '2 lines look valid.', tone: 'positive', open: { href: 'https://pay.example.com/r/1', external: true, spa: null } }) }
      : { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } },
  { before: (window) => { window.open = (...args) => opened.push(args) } })
  await app.click(app.$('header ~ * button[aria-label="More"], main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Check import')))
  const csv = app.fieldInput('Csv')
  assert.equal(csv.tagName, 'TEXTAREA')
  assert.match(csv.className, /font-mono/)
  assert.equal(csv.getAttribute('spellcheck'), 'false')
  assert.ok(csv.closest('label').className.includes('col-span-full'), 'code takes the full width')
  await app.type(csv, 'a,b,c,d\ne,f,g,h')
  await app.click(app.button('Run check import'))
  await sleep(100)
  assert.deepEqual(opened[0], ['https://pay.example.com/r/1', '_blank', 'noopener'])
  assert.ok(app.$$('a').some((link) => link.getAttribute('href') === 'https://pay.example.com/r/1' && link.rel === 'noopener noreferrer'))
})

test('the Deleted toggle lists trash and swaps the row actions', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { show_in_list: true })] })
  schema.resources[0].title_field = 'title'
  schema.resources[0].abilities = { ...schema.resources[0].abilities, create: true, update: true, delete: true, soft_delete: true }
  schema.resources[0].list_query = { trashed: { enum: ['with', 'only'] } }
  schema.resources[0].actions = [
    actionEntry({ name: '@restore', label: 'Restore', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
    actionEntry({ name: 'publish', label: 'Publish', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], input_schema: { type: 'object', properties: {} } }),
  ]
  const app = await mount('/resources/articles', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles?') || path === '/resources/articles'
      ? { body: { data: [{ id: 1, title: path.includes('trashed=only') ? 'Gone' : 'Live' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: { 1: path.includes('trashed=only') ? { '@restore': null } : { publish: null } }, ...(path.includes('trashed=only') ? { trashed: [1] } : {}) } }
      : { body: { data: {} } })
  const liveRow = app.$$('tbody tr').find((row) => row.textContent.includes('Live'))
  assert.equal(liveRow.dataset.trashed, undefined, 'live rows are not muted')
  const rowMenu = async () => {
    await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
    const items = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
    app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await sleep(20)
    return items
  }
  const live = await rowMenu()
  assert.ok(live.includes('Publish') && !live.includes('Restore'), JSON.stringify(live))
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Deleted'))
  await sleep(100)
  const paths = app.calls.map((call) => call.path)
  assert.ok(paths.some((path) => path.startsWith('/resources/articles?') && path.includes('trashed=only')), JSON.stringify(paths))
  assert.ok(paths.includes('/resources/articles/count?trashed=only'), 'the count follows the Deleted view')
  assert.equal(app.dom.window.location.search, '?trashed=only')
  const link = app.$$('a').find((anchor) => anchor.textContent === 'Gone')
  assert.match(link.getAttribute('href'), /\/resources\/articles\/records\/1\?trashed=1$/)
  const row = link.closest('tr')
  assert.equal(row.dataset.trashed, 'true')
  assert.match(row.className, /text-muted-foreground/, 'a trashed row is muted')
  assert.match(row.className, /\bh-11\b/, 'at the live row height')
  const deleted = await rowMenu()
  assert.ok(deleted.includes('Restore') && !deleted.includes('Publish'), JSON.stringify(deleted))
})

test('Deleted rows offer the built-ins the list allows on each, in the row menu and in bulk', async () => {
  const schema = trashSchema()
  schema.resources[0].actions.push(
    actionEntry({ name: '@force_delete', label: 'Delete permanently', description: '', side_effect: 'destructive', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
  )
  const app = await mount('/resources/articles?trashed=only', schema, () => ({
    body: {
      data: [{ id: 1, title: 'Restorable' }, { id: 2, title: 'Purgeable' }],
      page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {}, trashed: [1, 2],
      row_actions: { 1: { '@restore': null }, 2: { '@force_delete': null } },
    },
  }))
  await sleep(50)
  const menuOf = async (index) => {
    await app.click(app.$$('tbody tr')[index].querySelector('button[aria-label="Open row menu"]'))
    const items = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
    app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await sleep(20)
    return items
  }
  const first = await menuOf(0)
  assert.ok(first.includes('Restore') && !first.includes('Delete permanently'), JSON.stringify(first))
  const second = await menuOf(1)
  assert.ok(second.includes('Delete permanently') && !second.includes('Restore'), JSON.stringify(second))

  const boxes = app.$$('tbody input[type=checkbox]')
  await app.click(boxes[0])
  const bar = () => app.$$('button').map((button) => button.textContent.trim())
  assert.ok(bar().includes('Restore') && !bar().includes('Delete permanently'), JSON.stringify(bar()))
  await app.click(boxes[1])
  assert.ok(!bar().includes('Restore') && !bar().includes('Delete permanently'), 'nothing runs on both: ' + JSON.stringify(bar()))
})

test('an action\'s in-app open link drops an older read of the list it opens', async () => {
  const schema = m9Manifest()
  schema.resources.push(resourceEntry({
    ...structuredClone(schema.resources[0]),
    slug: 'tags', label: 'Tag', plural_label: 'Tags', title_field: 'name', list_columns: null, metrics: [], views: [], filters: [], related: [],
    fields: [field('id', { type: 'integer' }, { writable: false }), field('name', { type: 'string' }, { show_in_list: true })],
    actions: [],
  }))
  schema.resources[0].actions = [actionEntry({ name: 'tag_all', label: 'Tag all', description: '', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} } })]
  let ran = false
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      ran = true
      return { body: completed({ message: 'Tagged.', open: { href: '/admin/resources/tags', external: false, spa: '/resources/tags' } }) }
    }
    if (path.startsWith('/resources/tags?')) return ran ? { body: { data: [{ id: 2, name: 'New' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : { body: { data: [{ id: 1, name: 'Old' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 600 }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Tag all')))
  // A read of the tags list from before the action, still in flight when the link opens.
  const query = '?fields=name%2Cid&count=false'
  void cacheApi(app).load(['list', 'tags', query], `/resources/tags${query}`)
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Tag all').click()
  await sleep(150)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/tags')
  const reads = app.calls.filter((call) => call.path.startsWith('/resources/tags?')).map((call) => call.path)
  assert.deepEqual(reads, [`/resources/tags${query}`, `/resources/tags${query}`], 'the page reads the same key again instead of sharing the older read')
  await sleep(700)
  assert.match(app.$('tbody').textContent, /New/)
  assert.doesNotMatch(app.$('tbody').textContent, /Old/, 'the older reply never lands')
})

test('an action\'s 403 on a record page keeps the modal and its error', async () => {
  const app = await mount('/resources/articles/records/1', m9Manifest(), (method, path) => {
    if (method === 'POST') return { status: 403, body: { error: { code: 'forbidden', message: "You can't publish this article." } } }
    if (path === '/resources/articles/records/1') return recordReply()
    return incidental(method, path)
  })
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Publish'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  await sleep(300)
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog, 'the modal stays')
  assert.match(dialog.textContent, /You can't publish this article\./)
})

test('an action\'s visit or in-app link into another resource refreshes that resource\'s views and records', async () => {
  const schema = m9Manifest()
  schema.resources.push(resourceEntry({
    ...structuredClone(schema.resources[0]),
    slug: 'tags', label: 'Tag', plural_label: 'Tags', title_field: 'name', list_columns: null, metrics: [], filters: [], related: [],
    views: [{ name: 'recent', label: 'Recent', help: null, badge: null, count: false }],
    fields: [field('id', { type: 'integer' }, { writable: false }), field('name', { type: 'string' }, { show_in_list: true })],
    actions: [],
  }))
  schema.resources[0].actions = [
    actionEntry({ name: 'make_tag', label: 'Make tag', description: '', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} } }),
    actionEntry({ name: 'tag_all', label: 'Tag all', description: '', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} } }),
  ]
  let ran = false
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      ran = true
      return path.endsWith('/make_tag')
        ? { body: completed({ message: 'Made.', visit: { resource: 'tags', id: '2' } }) }
        : { body: completed({ message: 'Tagged.', open: { href: '/admin/resources/tags', external: false, spa: '/resources/tags' } }) }
    }
    if (path === '/resources/tags/records/2') return recordReply({ id: 2, name: ran ? 'New tag' : 'Old tag' })
    if (path.startsWith('/resources/tags/views')) return { body: { data: [{ name: 'recent', count: ran ? 9 : 1, exact: true }] } }
    if (path.startsWith('/resources/tags')) return { body: { data: [{ id: 2, name: ran ? 'New tag' : 'Old tag' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const cache = cacheApi(app)
  // Both read before the actions ran, and still fresh in this tab's cache.
  await cache.load(['record', 'tags', '2', '?with=pending'], '/resources/tags/records/2?with=pending')
  await cache.load(['views', 'tags', ''], '/resources/tags/views')
  const run = async (label) => {
    await app.click(app.$('main button[aria-label="More"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes(label)))
    await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === label))
    await sleep(200)
  }
  await run('Make tag')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/tags/records/2')
  assert.match(app.$('main h1').textContent, /New tag/, 'the visit opens a fresh record')
  popTo(app, '/resources/articles')
  await sleep(200)
  const viewReads = () => app.calls.filter((call) => call.path.startsWith('/resources/tags/views')).length
  ran = false
  await cache.load(['views', 'tags', ''], '/resources/tags/views')
  const before = viewReads()
  await run('Tag all')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/tags')
  assert.ok(viewReads() > before, 'the open link refetched the views it shows')
})

test('a dismissed run that answers late leaves a newer all-matching selection whole', async () => {
  const schema = withAction(m10Manifest(), actionEntry({ name: 'archive', label: 'Archive', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row'], max_targets: 1000, confirm_text: 'Sure?' }))
  const offered = { archive: null }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (method === 'POST') return { body: completed({ message: 'Archived.' }), delay: 900 }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: { 1: offered, 2: offered, 3: offered } } }
  })
  await app.click(app.$('tbody tr button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Archive'))
  dialogButton(app, 'Archive').click()
  await sleep(30)
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(30)
  app.$('input[aria-label="Select all"]').click()
  await sleep(30)
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Archived\./.test(text))))
  assert.match(app.$('[data-bulk]')?.textContent ?? '', /All matching/)
})

test('the all-matching banner needs an action above 100 targets, clears on a filter change, and submits only after the exact count', async () => {
  const schema = withAction(m10Manifest(), actionEntry({ name: 'archive', label: 'Archive', side_effect: 'mutating', target: 'records', placement: ['bulk'], queued: { timeout_seconds: 900 }, max_targets: 1000 }))
  const reply = (method, path) => {
    if (path.endsWith('/dry-run')) return { body: dryRun(), delay: 300 }
    if (method === 'POST') return { status: 202, body: { status: 'queued', run_id: 'r5', queued_at: new Date().toISOString() } }
    if (path.startsWith('/runs/')) return { body: { data: runView('r5'), actors: NO_ACTORS } }
    if (path === '/inbox') return { body: inbox() }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }
  const plain = await mount('/resources/articles', m10Manifest(), reply)
  plain.$('input[aria-label="Select all"]').click()
  await sleep(50)
  assert.doesNotMatch(plain.$('[data-bulk]').textContent, /Select all matching/, 'no action above 100 targets: no banner')

  const app = await mount('/resources/articles?q=mug', schema, reply)
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  assert.doesNotMatch(app.$('[data-bulk]').textContent, /Select all matching/, 'only when every row on the page is selected')
  app.$('input[aria-label="Select all"]').click()
  await sleep(50)
  const bar = app.$('[data-toolbar]')
  const height = bar.style.height
  assert.match(app.$('[data-bulk]').textContent, /All 3 on this page are selected/)
  assert.match(app.$('[data-bulk]').className, /whitespace-nowrap/, 'the bar never wraps')
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  assert.match(app.$('[data-bulk]').textContent, /All matching/)
  assert.equal(bar.style.height, height, 'the bar keeps its height')
  const offered = app.$$('[data-bulk] button').map((button) => button.textContent)
  assert.ok(offered.includes('Archive') && !offered.includes('Publish') && !offered.includes('Purge'), offered.join(','))

  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Archive'))
  const summary = app.$('[role=dialog] [data-dry-run]')
  assert.ok(summary, 'the dry-run summary is there at once')
  assert.match(summary.className, /min-h-/, 'with its height reserved')
  assert.ok(summary.querySelector('[data-pending]'), 'its placeholder goes through Pending')
  assert.equal(dialogButton(app, 'Archive').disabled, true, 'submit waits for the exact count')
  const dry = app.writes().find((call) => call.path === '/resources/articles/actions/archive/dry-run')
  assert.deepEqual(dry.body, { target_query: { q: 'mug' }, input: {} })
  await sleep(350)
  const text = app.$('[role=dialog] [data-dry-run]').textContent
  for (const part of [/40 match/, /37 will run/, /3 skipped: Already off sale\./, /Runs in the background/]) assert.match(text, part)
  assert.equal(dialogButton(app, 'Archive').disabled, false)
  await app.click(dialogButton(app, 'Archive'))
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/articles/actions/archive', body: { target_query: { q: 'mug' }, input: {} } })

  app.$('input[aria-label="Select all"]').click()
  await sleep(50)
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Select all matching'))
  popTo(app, '/resources/articles?q=cup')
  await sleep(200)
  assert.ok(!app.$('[data-bulk]') || !/All matching/.test(app.$('[data-bulk]').textContent), 'a filter change clears it')
})

test('SecretReveal blocks Escape until copied or confirmed; after close the value is nowhere', async () => {
  const schema = withAction(m10Manifest(), actionEntry({ name: 'rotate', label: 'Rotate key', side_effect: 'destructive', target: 'records', placement: ['row'], reveals: true }))
  const reply = (method) => (method === 'POST'
    ? { body: completed({ message: 'Key rotated.', reveal: { label: 'Portal API key', value: 'sk-SECRET-123', note: 'Paste it into the portal.' } }) }
    : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature', 'rotate']) } })
  const clipboard = (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async () => undefined }, configurable: true })
  const app = await mount('/resources/articles', schema, reply, { before: clipboard })
  const escape = async () => {
    app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await sleep(80)
  }
  const reveal = async () => {
    await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Rotate key'))
    await app.click(dialogButton(app, 'Rotate key'))
  }
  await reveal()
  const sent = app.writes().at(-1).body
  assert.equal(typeof sent.idempotency_key, 'string', 'a reveal carries a key minted per opening')
  const text = app.$('[role=dialog]').textContent
  for (const part of [/sk-SECRET-123/, /Portal API key/, /Paste it into the portal\./, /You won.t see it again/]) assert.match(text, part)
  await escape()
  assert.ok(app.$('[role=dialog]'), 'Escape does not close it before a copy')
  assert.match(app.$('[role=dialog]').textContent, /sk-SECRET-123/)
  await app.click(dialogButton(app, 'Copy'))
  await escape()
  assert.ok(app.$('[role=dialog]') === null, 'once copied, Escape closes it')
  const everywhere = () => [app.dom.window.document.body.innerHTML, JSON.stringify({ ...app.dom.window.sessionStorage }), cacheApi(app).dump(), app.dom.window.location.href].join('\n')
  assert.doesNotMatch(everywhere(), /sk-SECRET-123/)

  await reveal()
  assert.notEqual(app.writes().at(-1).body.idempotency_key, sent.idempotency_key, 'a new opening, a new key')
  await escape()
  await app.click(dialogButton(app, 'Close without copying'))
  assert.ok(app.$('[role=dialog]') === null, 'or closes once that is confirmed')
  assert.doesNotMatch(everywhere(), /sk-SECRET-123/)

  await reveal()
  cacheApi(app).setRevision('"rotated"')
  await sleep(80)
  assert.doesNotMatch(app.dom.window.document.body.innerHTML, /sk-SECRET-123/, 'an identity change clears the slot')
})

test('an action input string array keeps its duplicates and its comma control', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false })] })
  schema.resources[0].actions = [actionEntry({
    name: 'tag', label: 'Tag', description: '', side_effect: 'mutating', target: 'standalone', placement: ['index'],
    input_schema: { type: 'object', properties: { words: { type: 'array', items: { type: 'string' }, description: 'Words to add, comma-separated.' } }, required: ['words'] },
  })]
  const app = await mount('/resources/articles', schema, (method) => (method === 'POST' ? { body: completed({ message: 'Done.' }) } : { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('header ~ * button[aria-label="More"], main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Tag')))
  assert.match(app.$('[role=dialog]').textContent, /Words to add, comma-separated\./, 'action help still shows')
  await app.type(app.fieldInput('Words'), 'a, a, b')
  await app.click(app.button('Run tag'))
  await sleep(100)
  assert.deepEqual(app.writes()[0].body.input, { words: ['a', 'a', 'b'] })
})

test('FileInput uploads first, the uploading counter blocks submit, and the form sends { upload } only when it changed', async () => {
  const app = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path, body) => {
    if (method === 'POST' && path === '/uploads') return { status: 201, body: { upload: 'upl_new', name: 'new.png', type: 'image/png', size: 3, expires_at: '2026-12-06T00:00:00Z' }, delay: 300 }
    if (method === 'PATCH') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v2', links: {} } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  })
  const row = app.$('[data-file-input]')
  assert.match(row.className, /h-16/, 'an image row is 64 px')
  assert.match(row.textContent, /mug\.png/)
  assert.equal(row.querySelector('img').getAttribute('src'), '/admin/api/v2/resources/articles/records/1/files/image?v=abc123')
  assert.equal(app.$('[data-field=image]').tagName, 'DIV', 'a file control is never inside a <label>')

  await m17Choose(app, 'new.png')
  const upload = app.calls.find((call) => call.path === '/uploads')
  assert.deepEqual([...upload.body.keys()], ['resource', 'field', 'file'], 'text parts first')
  assert.equal(upload.body.get('resource'), 'articles')
  assert.equal(upload.body.get('field'), 'image')
  await app.submit()
  assert.equal(app.writes().filter((call) => call.method === 'PATCH').length, 0, 'submit waits for the upload')
  assert.ok(app.button('Save changes').disabled)
  assert.match(app.$('[data-file-input]').className, /h-16/, 'the row keeps its height while uploading')
  await sleep(400)
  assert.match(app.$('[data-file-input]').textContent, /new\.png/)
  assert.match(app.$('[data-file-input] img').getAttribute('src'), /^blob:/, 'an image previews from its object URL')
  await app.submit()
  await sleep(100)
  const patch = app.writes().find((call) => call.method === 'PATCH')
  assert.deepEqual(patch.body, { image: { upload: 'upl_new' } })
})

test('Value renders the read object, { upload } and a raw legacy string (as the label, never the string); a trashed record adds trashed=with', async () => {
  const schema = m17FileSchema()
  schema.resources[0].fields.push(field('legacy', { type: ['object', 'null'], title: 'Contract' }, { kind: 'file', file: { ...m17FileHints.file, image: false } }))
  schema.resources[0].fields.push(field('pending', { type: ['object', 'null'] }, m17FileHints))
  const app = await mount('/resources/articles/records/1?trashed=1', schema, (method, path) =>
    path.startsWith('/resources/articles/records/1') ? { body: { data: { id: 1, title: 'A', image: m17Image, legacy: 'backroom/products/9Kc0Qx.pdf', pending: { upload: 'upl_x' }, deleted_at: '2026-12-01T00:00:00Z' }, version: 'v1', trashed: true, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  const text = app.dom.window.document.body.textContent
  assert.doesNotMatch(text, /backroom\/products|9Kc0Qx/, 'never the key')
  assert.match(text, /Contract/)
  assert.match(text, /New file/)
  const box = app.$('[data-file-value] img')
  assert.equal(box.getAttribute('width'), '160')
  assert.equal(box.getAttribute('src'), '/admin/api/v2/resources/articles/records/1/files/image?v=abc123&trashed=with')
  assert.equal(app.$('[data-file-value] a').getAttribute('href'), '/admin/api/v2/resources/articles/records/1/files/image?v=abc123&download=1&trashed=with')
})

test('a header action renders from the page reply\'s schema for a viewer without List on its resource', async () => {
  const schema = m17PageSchema([m17Board()])
  const [articles] = schema.resources.splice(0, 1)
  schema.pages[0].actions = [{ resource: 'articles', action: 'import_feed', schema: articles.actions[0], resource_label: 'Article', resource_plural_label: 'Articles' }]
  const app = await mount('/pages/ops', schema, m17PageApi())
  const button = app.button('Import feed')
  assert.ok(button, 'the header action, from the page reply')
  await app.click(button)
  assert.ok(app.$('[role=dialog]'), 'it opens the action\'s modal')
  assert.match(app.$('[role=dialog]').textContent, /Import feed/)
})

test('row links come after the row actions and before the destructive separator', async () => {
  const schema = m17LinkSchema()
  schema.resources[0].actions = [actionEntry({ name: 'discount', label: 'Discount', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['row'], approval: null })]
  const app = await mount('/resources/articles', schema, (method, path) =>
    isRows(path) ? { body: { data: [{ id: 1, title: 'A' }], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, links: { 1: { '@shop': m17Shop, '@orders': m17Orders } }, row_actions: { 1: { discount: null } } } } : incidental(method, path))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  const order = [...app.$('[role=menu]').children].map((child) => (child.getAttribute('role') === 'menuitem' ? child.textContent : '|'))
  assert.deepEqual(order, ['View', 'Edit', '|', 'Discount', 'View in shop', 'Customer orders', '|', 'Delete'])
})

test('an action input or shape property named `name`, `slug` or `default` is translated like any other', async () => {
  const core = await i18nCore({ locale: 'ru', name: 'Русский', app: { 'Full name': 'Полное имя', 'Who it is for.': 'Для кого.', Go: 'Вперёд' } })
  const property = { type: 'string', title: 'Full name', description: 'Who it is for.' }
  const translated = core.translateManifest({
    panel: {},
    resources: [resourceEntry({ slug: 'a', label: 'A', plural_label: 'As', fields: [{ type: 'object', title: 'Full name', properties: { default: property }, 'x-admin': { name: 'shape' } }], actions: [actionEntry({ name: 'go', label: 'Go', input_schema: { type: 'object', properties: { name: property, slug: property, pattern: property } } })] })],
  })
  const input = translated.resources[0].actions[0].input_schema.properties
  for (const name of ['name', 'slug', 'pattern']) assert.deepEqual([input[name].title, input[name].description], ['Полное имя', 'Для кого.'], name)
  assert.equal(translated.resources[0].actions[0].label, 'Вперёд')
  assert.equal(translated.resources[0].fields[0].properties.default.title, 'Полное имя')
  assert.equal(translated.resources[0].fields[0]['x-admin'].name, 'shape', 'a name stays a name')
})

test('an action group is a card of buttons; an inline group shares one form and sends the clicked action with its values', async () => {
  const sections = [
    { kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('late', 'value')] },
    { kind: 'actions', id: 'actions-1', label: 'Checks', inline: false, actions: [m27PageAction('check_links', 'Check links', { side_effect: 'read_only', input_schema: { type: 'object', properties: {} } })] },
    { kind: 'actions', id: 'actions-2', label: 'Orders', inline: true, actions: [m27PageAction('approve_all', 'Approve all'), m27PageAction('hold_all', 'Hold all', { approval: { by: ['admin'], ttl_seconds: 3600 } })] },
    { kind: 'actions', id: 'actions-3', label: 'Empty', inline: false, actions: [] },
  ]
  const app = await mount('/pages/ops', m17PageSchema(sections, { actions: [] }), (method, path, body) => {
    if (path.startsWith('/pages/ops/items/late')) return { body: m27Item('late', valueCard(3)) }
    if (method === 'POST' && path === '/resources/page.ops/actions/hold_all') return { status: 202, body: awaiting('ap1') }
    if (method === 'POST') return { body: completed({ message: 'Done.' }) }
    return incidental(method, path)
  })
  const group = app.$('[data-section="actions-1"]')
  assert.match(group.textContent, /Checks/)
  assert.ok([...group.querySelectorAll('button')].some((button) => button.textContent === 'Check links'))
  assert.ok(app.$('[data-section="actions-3"]') === null, 'a group with no button is not shown')
  const inline = app.$('[data-section="actions-2"][data-actions=inline]')
  assert.ok(inline)
  assert.deepEqual([...inline.querySelectorAll('button[type=submit]')].map((button) => button.textContent), ['Approve all', 'Hold all'])
  await app.type(inline.querySelector('input'), 'Rush')
  const lateReads = () => app.calls.filter((call) => call.path.startsWith('/pages/ops/items/late')).length
  const readsBefore = lateReads()
  await app.click([...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Hold all'))
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog, 'the clicked action\'s own modal')
  assert.match(dialog.textContent, /Hold all/)
  assert.match(dialog.textContent, /approve/i, 'its own approval note')
  assert.equal(app.fieldInput('Note').value, 'Rush', 'with the inline form\'s values')
  await app.click(dialogButton(app, 'Request approval'))
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/page.ops/actions/hold_all', body: { target_ids: [], input: { note: 'Rush' } } })
  assert.ok(app.$('[role=dialog]') === null)
  await app.click([...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Approve all'))
  await app.click(dialogButton(app, 'Run approve all'))
  assert.equal(app.writes().at(-1).path, '/resources/page.ops/actions/approve_all')
  await sleep(200)
  assert.ok(lateReads() > readsBefore, 'the page\'s items refresh after a page action')
})

test('an upload\'s refusal shows on its input and sends no request', async () => {
  const uploads = m29Uploads({ status: 413, body: { error: { code: 'too_large', message: 'The file is too large.', key: 'error.upload_too_large', params: {}, trace_id: 't-413' } } })
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import()), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : uploads(method, path) ?? { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  await m29OpenImport(app)
  await m29Choose(app, ['prices.csv'])
  await app.click(dialogButton(app, 'Run import prices'))
  await sleep(50)
  assert.match(app.$('[data-field=file]').textContent, /The file is too large\./)
  assert.equal(app.writes().filter((call) => call.path.startsWith('/resources/')).length, 0)
})

test('a list input collects files in order, up to max_files, and a chip removes one', async () => {
  const uploads = m29Uploads()
  const action = m29Import({ name: 'attach_docs', label: 'Attach documents', input_schema: { type: 'object', properties: { docs: m29List('@attach_docs.docs', 3) }, required: ['docs'] } })
  const app = await mount('/resources/articles', withAction(m10Manifest(), action), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : uploads(method, path) ?? (method === 'POST' ? { body: completed({ message: 'Attached.' }) } : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Attach documents'))
  assert.ok(app.$('[data-action-files] input[type=file]').multiple)
  await m29Choose(app, ['a.csv', 'b.csv'])
  await m29Choose(app, ['c.csv', 'd.csv'])
  assert.deepEqual(app.$$('[data-file-chip]').map((chip) => chip.textContent.split('.csv')[0]), ['a', 'b', 'c'], 'at most max_files')
  assert.match(app.$('[data-action-files]').textContent, /3 files of 3/)
  await app.click(app.$('[data-action-files] button[aria-label="Remove b.csv"]'))
  await app.click(dialogButton(app, 'Run attach documents'))
  await sleep(50)
  assert.deepEqual(m29UploadCalls(app).map((call) => call.body.get('file').name), ['a.csv', 'c.csv'])
  assert.deepEqual(app.writes().at(-1).body.input, { docs: [{ upload: 'upl_1' }, { upload: 'upl_2' }] })
})

test('an inline group\'s files upload for the clicked action only', async () => {
  const uploads = m29Uploads()
  const input = (name) => ({ type: 'object', properties: { file: m29Single(`@${name}.file`) }, required: ['file'] })
  const sections = [{ kind: 'actions', id: 'actions-1', label: 'Prices', inline: true, actions: [
    m27PageAction('import_prices', 'Import prices', { input_schema: input('import_prices') }),
    m27PageAction('check_prices', 'Check prices', { input_schema: input('import_prices') }),
  ] }]
  const app = await mount('/pages/ops', m17PageSchema(sections, { actions: [] }), (method, path) =>
    uploads(method, path) ?? (method === 'POST' ? { body: completed({ message: 'Done.' }) } : incidental(method, path)))
  const inline = app.$('[data-section="actions-1"][data-actions=inline]')
  await m29Choose(app, ['prices.csv'], '[data-section="actions-1"]')
  assert.equal(m29UploadCalls(app).length, 0)
  await app.click([...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Check prices'))
  assert.match(app.$('[role=dialog] [data-action-files]').textContent, /prices\.csv/, 'the modal starts from the inline files')
  await app.click(dialogButton(app, 'Run check prices'))
  await sleep(50)
  const [upload] = m29UploadCalls(app)
  assert.deepEqual([upload.body.get('resource'), upload.body.get('field')], ['page.ops', '@check_prices.file'])
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/page.ops/actions/check_prices', body: { target_ids: [], input: { file: { upload: 'upl_1' } } } })
})

test('replacing a file inside an inline page action modal syncs the checked file back to the page form', async () => {
  const uploads = m29Uploads()
  const input = (name) => ({ type: 'object', properties: { file: m29Single(`@${name}.file`) }, required: ['file'] })
  const sections = [{ kind: 'actions', id: 'actions-1', label: 'Prices', inline: true, actions: [
    m27PageAction('check_prices', 'Check prices', { side_effect: 'read_only', input_schema: input('check_prices') }),
    m27PageAction('import_prices', 'Import prices', { input_schema: input('import_prices') }),
  ] }]
  const app = await mount('/pages/ops', m17PageSchema(sections, { actions: [] }), (method, path) =>
    uploads(method, path) ?? (method === 'POST' ? { body: completed({ message: 'Done.' }) } : incidental(method, path)))
  const inline = app.$('[data-section="actions-1"][data-actions=inline]')
  await m29Choose(app, ['original.csv'], '[data-section="actions-1"]')
  await app.click([...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Check prices'))
  await app.click(app.$('[role=dialog] button[aria-label="Remove original.csv"]'))
  await m29Choose(app, ['checked.csv'], '[role=dialog]')
  await app.click(dialogButton(app, 'Run check prices'))
  await sleep(50)
  assert.match(inline.textContent, /checked\.csv/, 'the inline form reflects the checked file')
  await app.click([...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Import prices'))
  assert.match(app.$('[role=dialog] [data-action-files]').textContent, /checked\.csv/)
  assert.doesNotMatch(app.$('[role=dialog] [data-action-files]').textContent, /original\.csv/)
})

test('a page\'s shared form stops on a value that breaks its rules, before any action\'s dialog', async () => {
  const input_schema = { type: 'object', properties: { copies: { title: 'Copies', type: 'integer', minimum: 1, maximum: 9 } }, required: ['copies'] }
  const sections = [{ kind: 'actions', id: 'actions-1', label: 'Labels', inline: true, actions: [
    m27PageAction('print', 'Print', { input_schema }),
    m27PageAction('queue', 'Queue', { input_schema }),
  ] }]
  const app = await mount('/pages/ops', m17PageSchema(sections, { actions: [] }), incidental)
  const inline = app.$('[data-section="actions-1"]')
  const queue = [...inline.querySelectorAll('button[type=submit]')].find((button) => button.textContent === 'Queue')
  await app.type(inline.querySelector('input[type=number]'), '12')
  await app.click(queue)
  assert.ok(app.$('[role=dialog]') === null, 'no dialog opens')
  assert.match(inline.textContent, /Must be at most 9\./)
  await app.type(inline.querySelector('input[type=number]'), '3')
  await app.click(queue)
  assert.ok(app.$('[role=dialog]') !== null, 'the action\'s dialog opens')
  assert.deepEqual(app.writes(), [])
})

test('a Review that lost its upload uploads again; a second Review while uploading starts no second upload', async () => {
  const lost = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { file: ['The upload expired.'] }, field_keys: { file: [{ key: 'rule.upload_lost', params: {} }] } } } }
  let dry = lost
  let count = 0
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import({ preview: true })), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST' && path === '/uploads') {
      count += 1
      return { status: 201, body: { upload: `upl_${count}`, name: 'f', type: 'text/csv', size: 3, expires_at: '2030-01-01T00:00:00Z' }, delay: 150 }
    }
    if (path.endsWith('/dry-run')) return dry
    if (method === 'POST') return { body: completed({ message: 'Imported.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await m29OpenImport(app)
  await m29Choose(app, ['prices.csv'])
  // Two clicks while the first upload is still in flight: one upload.
  const review = dialogButton(app, 'Review')
  review.click()
  await sleep(10)
  review.click()
  await waitFor(() => app.writes().some((call) => call.path.endsWith('/dry-run')))
  await sleep(200)
  assert.equal(m29UploadCalls(app).length, 1, 'one upload for both clicks')
  assert.match(app.$('[data-field=file]').textContent, /The upload expired\./)

  // The lost token isn't reused: the next review uploads the file again.
  dry = { body: dryRun({ targets: dryTargets(0, 0), queued: null }) }
  await app.click(dialogButton(app, 'Review'))
  await waitFor(() => m29UploadCalls(app).length === 2)
  await sleep(200)
  assert.deepEqual(app.writes().at(-1).body.input, { file: { upload: 'upl_2' } })
})

test('a file control is named by its field label and says one file or files, with a count by number', async () => {
  const docs = m29Import({ name: 'attach_docs', label: 'Attach documents', input_schema: { type: 'object', properties: { docs: m29List('@attach_docs.docs', 3) }, required: ['docs'] } })
  const app = await mount('/resources/articles', withAction(withAction(m10Manifest(), m29Import()), docs), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await m29OpenImport(app)
  const single = app.$('[role=dialog] [data-action-files]')
  const label = app.dom.window.document.getElementById(single.getAttribute('aria-labelledby'))
  assert.match(label?.textContent ?? '', /^Price list/)
  assert.equal(single.getAttribute('aria-label'), null)
  assert.ok([...single.querySelectorAll('button')].some((button) => button.textContent === 'Choose a file'))
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(20)

  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Attach documents'))
  const list = () => app.$('[role=dialog] [data-action-files]')
  assert.ok([...list().querySelectorAll('button')].some((button) => button.textContent === 'Choose files'))
  await m29Choose(app, ['a.csv'])
  assert.match(list().textContent, /1 file of 3/)
  await m29Choose(app, ['b.csv'])
  assert.match(list().textContent, /2 files of 3/)
})

test('an action opened from a menu focuses its first file control, never the hidden input, and Escape returns to the trigger', async () => {
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import()), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  await m29OpenImport(app)
  const active = () => app.dom.window.document.activeElement
  assert.ok(active()?.textContent === 'Choose a file', `focus is on the Choose button, not ${active()?.outerHTML.slice(0, 80)}`)
  const dialog = app.$('[role=dialog]')
  // Tab from the last control wraps to the Choose button: the hidden input isn't in the trap.
  const controls = [...dialog.querySelectorAll('button, input, textarea, select')].filter((element) => !element.hidden && !element.disabled)
  controls.at(-1).focus()
  active().dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }))
  assert.ok(!active()?.hidden, 'Tab never lands on the hidden input')
  active().dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  await sleep(20)
  assert.ok(app.$('[role=dialog]') === null, 'Escape closed the dialog')
  assert.ok(active() === app.$('main button[aria-label="More"]'), `focus is back on the menu trigger, not ${active()?.outerHTML.slice(0, 80)}`)
})

test('an action that skips some targets says how many and why, and a refusal lists each reason', async () => {
  const skipped = (id, reason) => ({ id, reason_code: 'refused', reason })
  let reply = { body: completed({ message: null, outcomes: { completed: 1, rejected: [skipped('2', 'Already published.'), skipped('3', 'Already published.')], failed: [], not_attempted: [], truncated: false } }) }
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (method === 'POST') return reply
    if (path.startsWith('/resources/articles?')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  const publish = async () => {
    for (const box of app.$$('tbody input[type=checkbox]').slice(0, 3)) if (!box.checked) box.click()
    await sleep(50)
    await app.click(app.$$('main button').find((button) => button.textContent === 'Publish'))
    await app.click(dialogButton(app, 'Publish'))
    await sleep(50)
  }
  await publish()
  assert.match(app.$('[role=dialog] [data-skips]')?.textContent ?? '', /^2 skipped: Already published\.$/, 'the result counts the skipped targets by reason')
  assert.deepEqual(outside(app, 'Done'), [], 'said once')
  await app.click(dialogButton(app, 'Close'))

  reply = { status: 403, body: { error: { code: 'nothing_runnable', message: "Publish can't run on any of these records.", rejected: [skipped('1', 'Already published.'), { id: '2', reason_code: 'out_of_scope', reason: 'Not found, or not in your scope.' }] } } }
  await publish()
  const alert = app.$('[role=dialog]').textContent
  for (const part of [/can't run on any of these records/, /1 skipped: Already published\./, /1 skipped: Not found, or not in your scope\./]) assert.match(alert, part)
})

/** An action that suggests its input for one record: an integer amount and an optional reason. */
const m38Refund = (extra = {}) => actionEntry({
  name: 'refund', label: 'Refund', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], prefill: true,
  input_schema: { type: 'object', properties: { amount: { type: 'integer', title: 'Amount' }, reason: { type: ['string', 'null'], title: 'Reason' } }, required: ['amount'] },
  ...extra,
})
const m38Record = () => ({ body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null, refund: null } } })
const m38Rows = () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
const m38PrefillPath = '/resources/articles/actions/refund/prefill/1'
const m38OpenRefund = async (app) => {
  await app.click(app.$('button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Refund'))
}

test('a prefill shows a placeholder while it loads, then seeds the form the run sends', async () => {
  const app = await mount('/resources/articles/records/1', withAction(m10Manifest(), m38Refund()), (method, path) => {
    if (path === m38PrefillPath) return { body: { data: { amount: 6, reason: 'late' } }, delay: 1000 }
    if (method === 'POST') return { body: completed({ message: 'Refunded.' }) }
    if (path.startsWith('/resources/articles/records/1')) return m38Record()
    return incidental(method, path)
  })
  await m38OpenRefund(app)
  await sleep(150)
  assert.equal(app.$('[role=dialog] [data-prefill]')?.getAttribute('data-pending'), 'shown', 'the placeholder shows while the values load')
  assert.ok(app.fieldInput('Amount') === undefined, 'no form before the values arrive')
  await waitFor(() => app.fieldInput('Amount'))
  assert.ok(app.$('[role=dialog] [data-prefill]') === null, 'the placeholder is gone')
  assert.equal(app.fieldInput('Amount').value, '6')
  assert.equal(app.fieldInput('Reason').value, 'late')
  assert.equal(app.calls.filter((call) => call.path === m38PrefillPath).length, 1, 'read once')
  await app.click(dialogButton(app, 'Run refund'))
  await sleep(100)
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/articles/actions/refund', body: { target_ids: ['1'], input: { amount: 6, reason: 'late' } } })
})

test('a prefill that fails says so above an empty form', async () => {
  const app = await mount('/resources/articles/records/1', withAction(m10Manifest(), m38Refund()), (method, path) => {
    if (path === m38PrefillPath) return { status: 500, body: { error: { code: 'internal', message: 'Something went wrong.' } } }
    if (path.startsWith('/resources/articles/records/1')) return m38Record()
    return incidental(method, path)
  })
  await m38OpenRefund(app)
  await waitFor(() => app.fieldInput('Amount'))
  const alert = app.$('[role=dialog] [role=alert]')
  assert.match(alert?.textContent ?? '', /^The suggested values couldn't be loaded/)
  assert.match(alert.textContent, /Something went wrong\./)
  assert.equal(app.fieldInput('Amount').value, '')
  assert.equal(app.fieldInput('Reason').value, '')
})

test('an action on several records reads no prefill and opens its form at once', async () => {
  const app = await mount('/resources/articles', withAction(m10Manifest(), m38Refund()), (method, path) => (isRows(path) ? m38Rows() : incidental(method, path)))
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Refund'))
  assert.ok(app.fieldInput('Amount'), 'the form is there at once')
  assert.ok(app.$('[role=dialog] [data-prefill]') === null)
  await sleep(100)
  assert.ok(!app.calls.some((call) => call.path.includes('/prefill/')), 'no prefill read')
})

test('a dry run lists the targets it would skip, by reason', async () => {
  const preview = m38Refund({ name: 'archive', label: 'Archive', prefill: false, preview: true, on_refusal: 'skip_and_report', input_schema: { type: 'object', properties: {} } })
  const rejected = [{ id: '2', reason_code: 'refused', reason: 'Already archived.' }, { id: '3', reason_code: 'out_of_scope', reason: 'Not found, or not in your scope.' }]
  const app = await mount('/resources/articles', withAction(m10Manifest(), preview), (method, path) => {
    if (path === '/resources/articles/actions/archive/dry-run') {
      return { body: dryRun({ targets: { ...dryTargets(3, 1), skipped: [{ reason: 'Already archived.', count: 1 }, { reason: 'Not found, or not in your scope.', count: 1 }], rejected }, queued: null }) }
    }
    return isRows(path) ? m38Rows() : incidental(method, path)
  })
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 3)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Archive'))
  await waitFor(() => app.$('[role=dialog] [data-dry-run]')?.textContent.includes('skipped'))
  const summary = app.$('[role=dialog] [data-dry-run]').textContent
  for (const line of [/1 skipped: Already archived\./, /1 skipped: Not found, or not in your scope\./]) assert.match(summary, line)
})

test('a 409 stale_context shows the reason for each changed record', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (method === 'POST') {
      return { status: 409, body: { error: { code: 'stale_context', key: 'error.stale_context', params: { count: 1 }, message: '1 of the records changed since you read it. Read it again.', stale: ['2'], rejected: [{ id: '2', reason_code: 'stale_context', reason: 'Changed since you read it.' }] } } }
    }
    return isRows(path) ? m38Rows() : incidental(method, path)
  })
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Publish'))
  await app.click(dialogButton(app, 'Publish'))
  await sleep(100)
  const alert = app.$('[role=dialog]').textContent
  for (const part of [/1 of the records changed since you read it\. Read it again\./, /1 skipped: Changed since you read it\./]) assert.match(alert, part)
})

test('an integer computed option is sent as a number', async () => {
  const assign = actionEntry({
    name: 'assign', label: 'Assign', side_effect: 'mutating', target: 'standalone', placement: ['index'],
    input_schema: { type: 'object', properties: { supplier: { type: 'integer', title: 'Supplier', 'x-admin': { options: 'computed' } } }, required: ['supplier'] },
  })
  const app = await mount('/resources/articles', withAction(m10Manifest(), assign), (method, path) => {
    if (path === '/resources/articles/actions/assign/options/supplier') return { body: { data: [{ value: 7, label: 'Acme' }, { value: 8, label: 'Globex' }] } }
    if (method === 'POST') return { body: completed({ message: 'Assigned.' }) }
    return isRows(path) ? m38Rows() : incidental(method, path)
  })
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Assign'))
  await waitFor(() => app.fieldInput('Supplier')?.options.length === 3)
  const supplier = app.fieldInput('Supplier')
  supplier.value = '8'
  supplier.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
  await app.click(dialogButton(app, 'Run assign'))
  await sleep(100)
  assert.deepEqual(app.writes().at(-1).body, { target_ids: [], input: { supplier: 8 } })
})

// ── Imports ────────────────────────────────────────────────────────────────────────────────────

const m39Check = () => actionEntry({
  name: '@import_check', label: 'Import…', side_effect: 'read_only', target: 'standalone', placement: ['index'], queued: { timeout_seconds: 900 },
  input_schema: { type: 'object', properties: { file: m29Single('@import_check.file'), mode: { type: ['string', 'null'], enum: ['create', 'upsert', null], title: 'Mode' } }, required: ['file'] },
})
/** An `@import_check` run's report, as the server stores it. */
const m39Report = (extra = {}) => ({
  kind: 'import_check', format: 'csv', mode: 'create', match_on: null, file: { name: 'orders.csv', size: 60, sha256: '9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08' },
  rows: 4, would_create: 3, would_update: 0, unchanged: 0, invalid: 1, would_write: 3, codec_errors: 0, write_bound: 3,
  columns: ['number', 'quantity'], ignored_columns: [], sample_errors: [{ row: 4, line: 5, field: 'quantity', code: 'invalid', message: 'Must be a whole number.' }],
  sample_changes: [], samples_truncated: false, errors_file: true, errors_truncated: false, validate_hook: 'not_run',
  approval: { required: false, above: null, roles: [] }, commit_by: new Date(Date.now() + 3_600_000).toISOString(), ...extra,
})
const m39Run = (extra = {}, report = {}) => runView('c1', {
  action: '@import_check', action_label: 'Import…', status: 'succeeded', target_count: 0, can_cancel: false,
  progress: { total: 4, done: 4, failed: 0, skipped: 0 }, finished_at: new Date().toISOString(),
  result: { message: null, data: m39Report(report), view: null }, ...extra,
})
const m39Api = (run, commit) => (method, path) => {
  if (method === 'POST' && path === '/resources/articles/actions/@import') return commit
  if (path === '/runs/c1') return { body: { data: run, actors: NO_ACTORS } }
  if (path.startsWith('/runs/')) return { body: { data: runView(path.split('/')[2], { status: 'queued' }), actors: NO_ACTORS } }
  return incidental(method, path)
}
const m39Commit = (app) => app.$$('main button').find((button) => button.textContent === 'Commit this import')
/** Clicks "Commit this import", then the dialog's own button: a commit is asked for first. */
const m39Confirmed = async (app) => {
  await app.click(m39Commit(app))
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog, 'the commit asks first')
  await app.click([...dialog.querySelectorAll('button')].find((button) => button.textContent.trim() === 'Commit this import'))
}

test('the import sheet uses allowed modes, templates and one upload per check attempt', async () => {
  const action = m39Check()
  action.import_options = { modes: ['create', 'upsert'], csv_template_modes: ['upsert'] }
  action.input_schema.properties.format = { type: ['string', 'null'], enum: ['csv', 'jsonl', null] }
  const uploads = m29Uploads()
  let sent = 0
  const app = await mount('/resources/articles', withAction(m10Manifest(), action), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST' && path.endsWith('/@import_check')) {
      sent++
      if (sent === 1) return { status: 503, body: { error: { code: 'unavailable', message: 'Unavailable.' } } }
      if (sent === 2) return { status: 422, body: { error: { code: 'validation_failed', message: 'Expired.', field_keys: { file: [{ key: 'rule.upload_lost', params: {} }] } } } }
      return { status: 202, body: { status: 'queued', run_id: 'c1', queued_at: new Date().toISOString() } }
    }
    if (path.startsWith('/runs/')) return { body: { data: m39Run(), actors: NO_ACTORS } }
    return uploads(method, path) ?? m38Rows()
  })
  await app.click(app.$('main button[aria-label="More"]'))
  const items = app.$$('[role=menuitem]')
  for (const label of ['Export CSV', 'Export for re-import']) assert.ok(items.some((item) => item.textContent === label))
  await app.click(items.find((item) => item.textContent === 'Import…'))
  assert.ok(app.$('[data-import-sheet]'))
  assert.ok(!app.$('[data-import-sheet] a'))
  const choose = async (select, value) => {
    select.value = value
    select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
    await sleep(30)
  }
  const [mode, format] = app.$$('[data-import-sheet] select')
  assert.deepEqual([...mode.options].map((o) => o.value), ['create', 'upsert'])
  await choose(mode, 'upsert')
  assert.match(app.$('[data-import-sheet] a').href, /articles\/import-template\?mode=upsert/)
  await m29Choose(app, ['orders.csv'])
  assert.equal(app.$$('[data-import-sheet] select').length, 3)
  await choose(format, 'jsonl')
  assert.equal(app.$$('[data-import-sheet] select').length, 2)
  await app.type(app.$('[data-import-sheet] textarea'), '{"Order #":"number"}')
  for (let i = 0; i < 3; i++) await app.click(dialogButton(app, 'Check file'))
  const calls = app.writes().filter((call) => call.path.endsWith('/@import_check'))
  assert.equal(calls.length, 3)
  assert.ok(calls[0].body.idempotency_key)
  assert.equal(calls[0].body.idempotency_key, calls[1].body.idempotency_key)
  assert.notEqual(calls[1].body.idempotency_key, calls[2].body.idempotency_key)
  assert.deepEqual(calls[2].body.input, { file: { upload: 'upl_2' }, mode: 'upsert', format: 'jsonl', columns: { 'Order #': 'number' } })
  assert.equal(m29UploadCalls(app).length, 2)
  assert.equal(app.dom.window.location.pathname, '/admin/runs/c1')
})

test('an import checked or committed while the panel changed still leads to its run', async () => {
  const action = m39Check()
  action.import_options = { modes: ['create'], csv_template_modes: [] }
  action.input_schema.properties.format = { type: ['string', 'null'], enum: ['csv', 'jsonl', null] }
  const uploads = m29Uploads()
  const queued = (run_id) => ({ delay: 200, status: 202, body: { status: 'queued', run_id, queued_at: new Date().toISOString() } })
  const sheet = await mount('/resources/articles', withAction(m10Manifest(), action), (method, path) => {
    if (method === 'POST' && path.endsWith('/@import_check')) return queued('c1')
    if (path.startsWith('/runs/')) return { body: { data: m39Run(), actors: NO_ACTORS } }
    return uploads(method, path) ?? (isRows(path) ? page(rows3()) : incidental(method, path))
  })
  await sheet.click(sheet.$('main button[aria-label="More"]'))
  await sheet.click(sheet.$$('[role=menuitem]').find((item) => item.textContent === 'Import…'))
  await m29Choose(sheet, ['orders.csv'])
  await waitFor(() => !dialogButton(sheet, 'Check file').disabled)
  dialogButton(sheet, 'Check file').click()
  await waitFor(() => sheet.writes().some((call) => call.path.endsWith('/@import_check')))
  cacheApi(sheet).setRevision('"other"')
  await waitFor(() => sheet.dom.window.location.pathname === '/admin/runs/c1')

  const review = await mount('/runs/c1', m10Manifest(), m39Api(m39Run(), queued('r2')))
  await review.click(m39Commit(review))
  dialogButton(review, 'Commit this import').click()
  await waitFor(() => review.writes().some((call) => call.path.endsWith('/@import')))
  cacheApi(review).setRevision('"other"')
  await waitFor(() => toastTexts(review).some((text) => /Request sent.*View run/.test(text)))
  await review.click(review.button('View run'))
  assert.equal(review.dom.window.location.pathname, '/admin/runs/r2')
})

test('the review shows inert mapping and change samples and rechecks expiry after confirmation', async () => {
  const report = { mappings: [{ header: '<b>SKU</b>', field: 'product_id', lookup: 'sku' }], mappings_truncated: true,
    writes: { create: ['product_id'], update: [] }, sample_changes: [{ row: 1, line: 2, op: 'create', changes_hidden: 2, changes: [{ field: 'quantity', before: null, after: '<img src=x>' }] }],
    commit_by: new Date(Date.now() + 1800).toISOString() }
  assert.equal(checkValue('ImportReport', m39Report(report)), null)
  const app = await mount('/runs/c1', m10Manifest(), m39Api(m39Run({}, report), null))
  const review = app.$('[data-import-review]')
  assert.match(review.textContent, /<b>SKU<\/b> → product_id.sku/)
  assert.match(review.textContent, /null → "<img src=x>"/)
  assert.match(review.textContent, /Row 4, line 5/)
  assert.ok(!review.querySelector('img, b'))
  await app.click(m39Commit(app))
  const confirm = dialogButton(app, 'Commit this import')
  await waitFor(() => !m39Commit(app), 3000)
  await app.click(confirm)
  assert.equal(app.writes().filter((call) => call.path.endsWith('/@import')).length, 0)
  assert.match(app.$('main').textContent, /expired/)
})

test('a stale contract disables resubmission and a withheld result has no commit', async () => {
  const app = await mount('/runs/c1', m10Manifest(), m39Api(m39Run(), { status: 409, body: { error: { code: 'conflict', message: 'Changed contract.' } } }))
  await m39Confirmed(app)
  assert.ok(!m39Commit(app))
  assert.match(app.$('main').textContent, /Changed contract/)
  const hidden = await mount('/runs/c1', m10Manifest(), m39Api(m39Run({ result_withheld: true, result: null }), null))
  assert.ok(!m39Commit(hidden))
  assert.ok(!hidden.$('[data-import-review]'))
})

test('export for re-import keeps filters and adds only the version option', async () => {
  const app = await mount('/resources/articles?q=blue', m10Manifest(), (method, path) => shellRead(method, path) ? incidental(method, path) : m38Rows())
  const urls = []
  // Location.assign is non-configurable. Intercept the operation before JSDOM attempts navigation.
  const location = app.dom.window.location
  const impl = Object.getOwnPropertySymbols(location).find((key) => key.description === 'impl')
  location[impl].assign = (url) => urls.push(new URL(url, location.href))
  for (const label of ['Export CSV', 'Export for re-import']) {
    await app.click(app.$('main button[aria-label="More"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === label))
  }
  assert.equal(urls.length, 2)
  assert.equal(urls[0].searchParams.get('q'), 'blue')
  assert.equal(urls[0].searchParams.get('format'), 'csv')
  assert.ok(!urls[0].searchParams.has('with_version'))
  assert.equal(urls[1].searchParams.get('with_version'), '1')
  urls[1].searchParams.delete('with_version')
  assert.equal(urls[1].href, urls[0].href)
})

test('a stopped commit shows file rows and its errors download', async () => {
  const summary = { kind: 'import', check: 'check', mode: 'create', format: 'csv', match_on: null, file: m39Report().file,
    rows: 4, created: 1, updated: 0, unchanged: 0, rejected: 1, failed: 1, not_attempted: 1, denied: 0, allowed_writes: 4,
    outcomes: { completed: 1, rejected: [{ id: 'row:2', reason_code: 'record_changed', reason: 'Record changed.' }],
      failed: [{ id: 'row:3', reason: 'Invalid.' }], not_attempted: ['row:4'], truncated: false },
    stopped: 'max_errors', errors_file: true, errors_file_error: null, errors_truncated: false, after_import: 'not_run' }
  assert.equal(checkValue('ImportSummary', summary), null)
  const run = m39Run({ action: '@import', status: 'failed', outcomes: { failed: summary.outcomes.failed, skipped: [] },
    result: { message: 'Stopped.', data: summary, download: { name: 'errors.csv', url: '/admin/api/v2/runs/c1/artifact' } } })
  const app = await mount('/runs/c1', m10Manifest(), m39Api(run, null))
  for (const part of ['row:2', 'row:3', 'Record changed.', 'max_errors']) assert.ok(app.$('main').textContent.includes(part), part)
  assert.ok(app.$('main a[href*="/runs/c1/artifact"]'))
  assert.ok(!app.$('main a[href*="/records/"]'))
  assert.ok(!m39Commit(app))
})

test('a partial, malformed or live check cannot be committed', async () => {
  for (const run of [m39Run({ status: 'queued' }), m39Run({}, { would_write: 5 }), m39Run({}, { commit_by: 'never' })]) {
    const app = await mount('/runs/c1', m10Manifest(), m39Api(run, null))
    assert.ok(!m39Commit(app))
  }
})

test('the check fixture is a report the server can send', () => {
  assert.equal(checkValue('ImportReport', m39Report()), null)
})

test('"Import…" uploads the file to the check\'s input, then queues the check', async () => {
  const uploads = m29Uploads()
  const app = await mount('/resources/articles', withAction(m10Manifest(), m39Check()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST' && path === '/resources/articles/actions/@import_check') return { status: 202, body: { status: 'queued', run_id: 'c1', queued_at: new Date().toISOString() } }
    if (path.startsWith('/runs/')) return { body: { data: m39Run(), actors: NO_ACTORS } }
    return uploads(method, path) ?? { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const opener = app.$$('main button').find((button) => button.textContent === 'Import…')
  if (opener) await app.click(opener)
  else {
    await app.click(app.$('main button[aria-label="More"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Import…'))
  }
  await m29Choose(app, ['orders.csv'])
  await app.click(dialogButton(app, 'Run import…'))
  await sleep(50)
  assert.deepEqual(m29UploadCalls(app).map((call) => [call.body.get('field'), call.body.get('file').name]), [['@import_check.file', 'orders.csv']])
  const sent = app.writes().filter((call) => call.path.startsWith('/resources/'))
  assert.deepEqual(sent.map((call) => [call.path, call.body]), [['/resources/articles/actions/@import_check', { target_ids: [], input: { file: { upload: 'upl_1' } } }]])
})

test('"Commit this import" shows only on a succeeded, unexpired check that may commit, and posts the check', async () => {
  // Not on a check that failed, that expired, or that writes nothing.
  for (const [why, run] of [
    ['failed', m39Run({ status: 'failed', error: { code: 'validation_failed', message: 'The file is empty.', key: 'import.empty_header', params: {} } })],
    ['expired', m39Run({}, { commit_by: new Date(Date.now() - 1000).toISOString() })],
    ['nothing to write', m39Run({}, { would_create: 0, would_write: 0, unchanged: 3 })],
    ['another action', m39Run({ action: 'publish', action_label: 'Publish' })],
  ]) {
    const app = await mount('/runs/c1', m10Manifest(), m39Api(run, null))
    assert.ok(!m39Commit(app), why)
  }

  const app = await mount('/runs/c1', m10Manifest(), m39Api(m39Run(), { status: 202, body: { status: 'queued', run_id: 'r9', queued_at: new Date().toISOString() } }))
  assert.match(app.$('main').textContent, /Writes 3 rows\./)
  assert.doesNotMatch(app.$('main').textContent, /needs approval/)
  // It asks first, with the count it writes; cancelling sends nothing.
  await app.click(m39Commit(app))
  assert.match(app.$('[role=dialog]')?.textContent ?? '', /Commit 3 rows\?/)
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel'))
  await sleep(50)
  assert.equal(app.writes().filter((call) => call.path.startsWith('/resources/')).length, 0, 'cancelled')
  await m39Confirmed(app)
  await sleep(50)
  assert.deepEqual(app.writes().filter((call) => call.path.startsWith('/resources/')).map((call) => [call.path, call.body]), [['/resources/articles/actions/@import', { input: { check: 'c1' } }]])
  assert.equal(app.dom.window.location.pathname, '/admin/runs/r9')
})

test('a commit that needs approval says by whom and opens its request; a busy slot shows the server\'s message', async () => {
  const approval = { required: true, above: 2, roles: ['admin', 'ops_lead'] }
  const pending = { status: 202, body: { status: 'pending_approval', approval_id: 'a7', expires_at: new Date(Date.now() + 86_400_000).toISOString(), confirm_by: null, approver_roles: ['admin', 'ops_lead'] } }
  const app = await mount('/runs/c1', m10Manifest(), m39Api(m39Run({}, { approval }), pending))
  // The roles by their names, as an action's approval note says them, not their ids.
  assert.match(app.$('main').textContent, /It needs approval by Admin or Ops lead\./)
  // On a phone the button goes below the words.
  assert.ok(app.$('[data-import-commit]').classList.contains('max-sm:flex-col'))
  await app.click(m39Commit(app))
  await app.type(app.$('[role=dialog] textarea'), 'The spring list.')
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Commit this import'))
  await sleep(50)
  assert.deepEqual(app.writes().at(-1).body, { input: { check: 'c1' }, reason: 'The spring list.' })
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a7')

  const busy = { status: 409, body: { error: { code: 'conflict', message: 'Articles already has an import running.', key: 'import.busy', params: { resource: 'Articles' }, trace_id: 't-409' } } }
  const blocked = await mount('/runs/c1', m10Manifest(), m39Api(m39Run(), busy))
  await m39Confirmed(blocked)
  assert.ok(await waitFor(() => toastTexts(blocked).some((text) => /Couldn't commit the import/.test(text) && /already has an import running/.test(text))), toastTexts(blocked).join(' | '))
  assert.equal(blocked.dom.window.location.pathname, '/admin/runs/c1', 'it stays on the check')
  assert.ok(m39Commit(blocked) && !m39Commit(blocked).disabled, 'and may try again')
})

test('the import actions\' label and inputs are backroom\'s own text, translated by name; their values stay', async () => {
  const core = await i18nCore({ locale: 'ru', name: 'Русский', strings: { 'action.import': 'Импорт…', 'action.import_mode': 'Режим', 'action.import_mode_upsert': 'Создать или обновить', 'action.import_commit': 'Записать импорт' }, app: { 'Import…': 'Wrong' } })
  const check = m39Check()
  const translated = core.translateManifest({ panel: {}, resources: [resourceEntry({ slug: 'a', label: 'A', plural_label: 'As', fields: [], actions: [check, actionEntry({ name: '@import', label: 'Commit import', target: 'standalone', placement: [] })] })] })
  const [ours, commit] = translated.resources[0].actions
  assert.equal(ours.label, 'Импорт…', 'never the app catalog\'s entry for the English')
  assert.equal(commit.label, 'Записать импорт')
  const mode = ours.input_schema.properties.mode
  assert.equal(mode.title, 'Режим')
  assert.deepEqual(mode.enum, ['create', 'upsert', null], 'the values stay')
  // A key the catalog lacks falls back to backroom's English.
  assert.deepEqual(mode.oneOf.map((branch) => branch.title ?? branch.type), ['Create new records', 'Создать или обновить', 'null'])
  assert.equal(ours.input_schema.properties.file['x-admin'].target, '@import_check.file')
  core.setCatalog(null)
})

test('an import offered on a page, in its header or an action card, takes backroom\'s text as on its resource', async () => {
  const core = await i18nCore({ locale: 'ru', name: 'Русский', strings: { 'action.import': 'Импорт…', 'action.import_mode': 'Режим', 'action.restore': 'Восстановить' }, app: { Operations: 'Операции' } })
  const check = m39Check()
  const restore = actionEntry({ name: '@restore', label: 'Restore', builtin: true, placement: ['row'] })
  const resource = resourceEntry({ slug: 'a', label: 'A', plural_label: 'As', fields: [], actions: [check, restore] })
  const header = (schema) => ({ resource: 'a', action: schema.name, schema, resource_label: 'A', resource_plural_label: 'As' })
  const card = (id) => ({ kind: 'actions', id, label: null, inline: false, actions: [header(check), header(restore)] })
  const page = { id: 'operations', title: 'Operations', group: null, icon: null, nav: true, columns: 3, actions: [header(check)], sections: [card('shared')], tabs: [{ id: 'system', label: 'System', sections: [card('tabbed')] }] }
  const translated = core.translateManifest({ panel: {}, resources: [resource], pages: [page] })
  const [ours] = translated.pages
  assert.equal(ours.title, 'Операции')
  assert.equal(ours.actions[0].schema.label, 'Импорт…', 'the header button')
  assert.equal(ours.actions[0].schema.input_schema.properties.mode.title, 'Режим', 'and its form')
  for (const section of [ours.sections[0], ours.tabs[0].sections[0]]) {
    assert.deepEqual(section.actions.map((action) => action.schema.label), ['Импорт…', 'Восстановить'], `the ${section.id} card`)
  }
  assert.equal(page.actions[0].schema.label, 'Import…', 'the English manifest is left as it was')
  core.setCatalog(null)
})

test('a second review keeps the first one on screen as a change: dimmed, busy and inert', async () => {
  let reviews = 0
  const reprice = actionEntry({
    name: 'reprice', label: 'Reprice', preview: true, placement: ['bulk'],
    input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note' } } },
  })
  const app = await mount('/resources/articles', withAction(m10Manifest(), reprice), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/dry-run')) return { body: dryRun(), delay: (reviews += 1) > 1 ? 500 : 0 }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  await app.click(app.$$('[data-bulk] button').find((button) => button.textContent === 'Reprice'))
  const submit = () => app.$('[role=dialog] button[type=submit]')
  await app.type(app.fieldInput('Note'), 'first')
  await app.click(submit())
  assert.ok(await waitFor(() => /40 match/.test(app.$('[role=dialog] [data-dry-run]').textContent)), 'the first review')
  // Another input: the submit reviews it first, with the first review kept, as a change.
  await app.type(app.fieldInput('Note'), 'second')
  submit().click()
  await sleep(50)
  const kept = app.$('[role=dialog] [data-dry-run] [data-stale]')
  assert.ok(kept, 'the first review stays while the second loads')
  assert.equal(kept.getAttribute('data-stale'), 'change')
  assert.equal(kept.getAttribute('aria-busy'), 'true')
  assert.ok(kept.hasAttribute('inert'))
  assert.match(kept.textContent, /40 match/)
  assert.ok(await waitFor(() => app.$('[role=dialog] [data-dry-run] [data-stale]') === null), 'replaced once the second lands')
})

test('preset actions follow the active view and stay off details', async () => {
  const views = ['mine']
  const schema = m9Manifest({ actions: [actionEntry({ views }), actionEntry({ name: 'review', label: 'Review queue', target: 'standalone', views })] })
  schema.resources[0].views = [{ name: 'mine', label: 'Mine', help: null, badge: null, count: false }]
  const read = (method, path) => isRows(path)
    ? { body: { data: [article()], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: { 1: { publish: null } } } }
    : path.includes('/records/') ? recordReply() : incidental(method, path)
  const app = await mount('/resources/articles', schema, read)
  assert.ok(!app.$('tbody input[type=checkbox]'))
  assert.ok(!app.calls.some(({ path }) => path.includes('row_actions')))
  await app.click(app.$('[data-view=mine]'))
  assert.ok(app.$('tbody input[type=checkbox]'))
  await app.click(app.$('main button[aria-label="More"]'))
  assert.ok(app.$$('[role=menuitem]').some((item) => item.textContent === 'Review queue'))
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
  await sleep(30)
  assert.ok(app.calls.some(({ path }) => path.includes('row_actions')))
  await app.click(app.$('tbody button[aria-label="Open row menu"]'))
  assert.ok(app.$$('[role=menuitem]').some((item) => item.textContent === 'Publish'))
  await app.click(app.$('[data-view=""]'))
  assert.ok(!app.$('tbody input[type=checkbox]'))
  const detail = await mount('/resources/articles/records/1', schema, read)
  assert.ok(!detail.button('Publish'))
  if (detail.$('button[aria-label="More"]')) await detail.click(detail.$('button[aria-label="More"]'))
  assert.ok(!detail.$$('[role=menuitem]').some((item) => item.textContent === 'Publish'))
})

test('a prefilled action modal keeps user edits across a 422 validation error instead of resetting to prefill', async () => {
  const decide = actionEntry({
    name: 'decide',
    label: 'Decide request',
    primary: false,
    target: 'single',
    placement: ['detail'],
    prefill: true,
    input_schema: {
      type: 'object',
      properties: {
        refund: { type: 'boolean', title: 'Approve the refund' },
        note: { type: ['string', 'null'], title: 'Answer' },
      },
      required: ['refund'],
    },
  })
  const schema = withAction(m10Manifest(), decide)
  let calls = 0
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (path.endsWith('/prefill/1')) return { body: { data: { refund: true, note: 'Your money is on its way back.' } } }
    if (method === 'POST' && path.endsWith('/actions/decide')) {
      calls += 1
      if (calls === 1) return { status: 422, body: { error: { code: 'validation_failed', message: 'Say why.', fields: { note: ['Please add a reason.'] } } } }
      return { body: completed({ message: 'Declined.' }) }
    }
    if (path.startsWith('/resources/articles/records/1')) return { body: { data: article(), labels: {}, version: 'v1', actions: { publish: null, feature: null, decide: null } } }
    return incidental(method, path)
  })
  await app.click(app.$('button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'Decide request'))
  assert.ok(await waitFor(() => app.$('[role=dialog] input[type=checkbox]')))
  const box = () => app.$('[role=dialog] input[type=checkbox]')
  const note = () => app.$('[role=dialog] input[name=note]')
  assert.equal(box().checked, true)
  // Uncheck refund and clear note, then hit 422.
  await app.click(box())
  assert.equal(box().checked, false)
  await app.type(note(), '')
  await app.click(app.$('[role=dialog] button[type=submit]'))
  assert.ok(await waitFor(() => /Please add a reason/.test(app.$('[role=dialog]').textContent)))
  // Checkbox must remain unchecked after 422!
  assert.equal(box().checked, false, '422 must not reset refund back to prefill true')
  await app.type(note(), 'Need photo of item')
  await app.click(app.$('[role=dialog] button[type=submit]'))
  assert.ok(await waitFor(() => app.$('[role=dialog]') === null))
  assert.equal(app.writes().at(-1).body.input.refund, false)
  assert.equal(app.writes().at(-1).body.input.note, 'Need photo of item')
})

test('editing an input after dry-run dims the stale preview and resets the submit button back to Review', async () => {
  const reprice = actionEntry({
    name: 'reprice',
    label: 'Reprice',
    target: 'records',
    placement: ['bulk'],
    preview: true,
    approval: { by: ['admin'], ttl_seconds: 3600 },
    input_schema: { type: 'object', properties: { price: { type: 'string', title: 'Price' } }, required: ['price'] },
  })
  const app = await mount('/resources/articles', m9Manifest({ actions: [reprice] }), (method, path) => {
    if (path.endsWith('/dry-run')) return { body: dryRun({ changes: [{ id: '1', fields: { price: { before: 71.2, after: 'bad' } } }] }) }
    return isRows(path) ? { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path)
  })
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  await app.click(app.$$('[data-bulk] button').find((b) => b.textContent === 'Reprice'))
  const submit = () => app.$('[role=dialog] button[type=submit]')
  await app.type(app.fieldInput('Price'), 'bad')
  assert.equal(submit().textContent.trim(), 'Review')
  await app.click(submit())
  assert.ok(await waitFor(() => /71\.2 → bad/.test(app.$('[role=dialog] [data-dry-run]').textContent)))
  assert.equal(submit().textContent.trim(), 'Request approval')
  await app.type(app.fieldInput('Price'), '26.95')
  assert.equal(submit().textContent.trim(), 'Review', 'editing after review reverts submit label to Review')
  assert.match(app.$('[role=dialog] [data-dry-run] > div').className, /opacity-60/, 'stale preview dims')
})

test('ImportSheet focuses its error alert when column mapping JSON is invalid', async () => {
  const imp = m39Check()
  imp.import_options = { modes: ['create'], csv_template_modes: ['create'] }
  imp.input_schema.properties.format = { type: ['string', 'null'], enum: ['csv', null] }
  const app = await mount('/resources/articles', withAction(m10Manifest(), imp), (method, path) =>
    isRows(path) ? { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path),
  )
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'Import…'))
  await m29Choose(app, ['orders.csv'])
  await app.type(app.$('[data-import-sheet] textarea'), 'oops')
  await app.click(dialogButton(app, 'Check file'))
  await sleep(30)
  const alert = app.$('[data-import-sheet] [role=alert]')
  assert.ok(alert, 'invalid mapping shows alert')
  assert.ok(app.dom.window.document.activeElement === alert, 'alert receives focus so mobile users see it')
})
