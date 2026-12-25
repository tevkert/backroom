// SPA tests: sign-out, impersonation, view-as, the panel switcher and OAuth consent.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { after } from 'node:test'
import { NO_ACTORS, RECORD_ACTIONS, inbox, incidental, mount, page, runView, shellRead, sleep, test, testUrl } from './harness.mjs'
import { M18B_ADMIN, M32_FIELD_PROPS, M32_PAGE_PROPS, M33_SHELL_PROPS, actionEntry, auditRow, cacheApi, choose, csrfMismatch, deleteFirstRow, entry, field, isRows, lists, m10Manifest, m11Approval, m11Schema, m12Manifest, m17Choose, m17FileSchema, m17Image, m17PageSchema, m17Section, m17Settings, m27Item, m27Page, m27PageAction, m27Slot, m27Table, m30Banner, m30Panels, m31Api, m31Bar, m31Key, m31Manifest, m32Boot, m32Define, m32Dialog, m32DialogButton, m32PageApi, m32PageSchema, m32RefusalSoon, m32Until, m32Watch, m33Api, m33Manifest, m33ShellApp, m33WithShell, manifest, rejected, rows3, ruBootstrap, ruCatalog, sample, toastTexts, tokenRecord, waitFor, written } from './fixtures.mjs'

test('a failed sign-out says so and stays put', async () => {
  const app = await mount('/', manifest({ fields: [] }), (method, path) => (path === '/logout' ? { status: 500, body: '' } : incidental(method, path)), { bootstrap: { logoutUrl: '/logout' } })
  const account = app.$$('aside button').find((button) => button.textContent.includes('user:1'))
  await app.click(account)
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  assert.ok(app.dom.window.document.body.textContent.includes('Sign-out failed'), app.dom.window.document.body.textContent)
})

test('laravel-rust 0.3: a sign-out or a language change whose CSRF token is stale asks for a reload, not another try', async () => {
  const expired = /This page has expired\. Reload it and try again\./
  const signOut = await mount('/', manifest({ fields: [] }), (method, path) => (path === '/logout' ? csrfMismatch : incidental(method, path)), { bootstrap: { logoutUrl: '/logout' } })
  await signOut.click(signOut.$$('aside button').find((button) => button.textContent.includes('user:1')))
  await signOut.click(signOut.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  const said = toastTexts(signOut).join('|')
  assert.match(said, /Sign-out failed/)
  assert.match(said, expired)
  assert.doesNotMatch(said, /You are still signed in\. Try again\./)

  const language = await mount('/', manifest({ fields: [] }), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: ruCatalog() }
    if (path === '/locale') return csrfMismatch
    return incidental(method, path)
  }, { bootstrap: ruBootstrap })
  await language.click(language.$$('aside button').find((button) => button.textContent.includes('user:1')))
  await language.click(language.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'English'))
  assert.equal(language.dom.window.__backroomReloads ?? 0, 0)
  assert.match(toastTexts(language).join('|'), expired)
})

test('a successful sign-out clears the stored counts and drops in-flight ones', async () => {
  let counts = 0
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (path === '/logout') return { body: {} }
    if (path.startsWith('/resources/articles/count')) {
      counts += 1
      return { body: { total: counts * 100, exact: true } }
    }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  }, { bootstrap: { logoutUrl: '/logout' } })
  assert.equal(counts, 1)
  const account = app.$$('aside button').find((button) => button.textContent.includes('user:1'))
  await app.click(account)
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Dashboard').click()
  await sleep(80)
  app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles').click()
  await sleep(200)
  assert.equal(counts, 2, 'the count stored before sign-out was not reused')
})

test('the cache contract: a write drops its own resource\'s counts and replies; a write outside a resource and a sign-out drop all', async () => {
  const app = await mount('/', m10Manifest(), (_, path) => {
    if (path.includes('slow')) return { body: { total: 999, exact: true }, delay: 150 }
    if (path === '/badges') return { body: { data: {}, pages: {} }, delay: 150 }
    if (path === '/inbox') return { body: inbox() }
    return { body: { total: 5, exact: true } }
  })
  const cache = cacheApi(app)
  const articles = ['count', 'articles', '?q=x']
  const comments = ['count', 'comments', '?q=x']
  await cache.load(articles, '/resources/articles/count?q=x')
  await cache.load(comments, '/resources/comments/count?q=x')
  const inflightArticles = cache.load(['count', 'articles', '?q=slow'], '/resources/articles/count?q=slow')
  const inflightComments = cache.load(['count', 'comments', '?q=slow'], '/resources/comments/count?q=slow')
  const badges = cache.load(['badges', ''], '/badges')
  cache.afterWrite('articles')
  await Promise.all([inflightArticles, inflightComments, badges])
  assert.equal(cache.peek(['count', 'articles', '?q=slow']), null, 'the written resource\'s reply in flight is dropped')
  assert.ok(cache.peek(['count', 'comments', '?q=slow']), 'another resource\'s request stays current')
  assert.equal(cache.peek(['badges', '']), null, 'badges span every resource')
  assert.ok(cache.peek(articles), 'its stored entries are kept until they revalidate (shown dimmed)')

  const elsewhere = cache.load(['count', 'comments', '?q=slow2'], '/resources/comments/count?q=slow2')
  cache.afterWrite(null)
  await elsewhere
  assert.equal(cache.peek(['count', 'comments', '?q=slow2']), null, 'a write outside a resource drops every resource\'s replies')

  cache.forgetAll()
  assert.equal(cache.peek(comments), null, 'a sign-out or denial drops everything')
})

test('a sign-out or identity change mid-run drops its watcher; two runs finishing out of order each toast once', async () => {
  const finished = new Set()
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    const run = /^\/runs\/(r\d)$/.exec(path)?.[1]
    if (run) return { body: { data: runView(run, { status: finished.has(run) ? 'succeeded' : 'running' }), actors: NO_ACTORS } }
    if (path === '/inbox') return { body: inbox() }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const runs = app.dom.window.__backroomRuns
  const cache = cacheApi(app)
  const listReads = () => app.calls.filter((call) => call.method === 'GET' && isRows(call.path)).length

  runs.watch('r1')
  await sleep(100)
  cache.forgetAll()
  finished.add('r1')
  let lists = listReads()
  await sleep(2600)
  assert.deepEqual(runs.watching(), [], 'a sign-out drops the watcher')
  assert.equal(toastTexts(app).filter((text) => /succeeded/.test(text)).length, 0, 'no toast')

  runs.watch('r2')
  await sleep(100)
  cache.setRevision('"another"')
  finished.add('r2')
  await sleep(2600)
  assert.deepEqual(runs.watching(), [], 'an identity change drops it too')
  assert.equal(toastTexts(app).filter((text) => /succeeded/.test(text)).length, 0, 'no toast')

  finished.clear()
  runs.watch('r3')
  runs.watch('r4')
  runs.watch('r4')
  await sleep(100)
  lists = listReads()
  finished.add('r4')
  await waitFor(() => toastTexts(app).length >= 1)
  finished.add('r3')
  await sleep(2600)
  await sleep(2200)
  assert.equal(toastTexts(app).filter((text) => /succeeded/.test(text)).length, 2, toastTexts(app).join('|'))
  assert.equal(listReads() - lists, 2, 'one refresh per run')
})
const M18B_AS_MIA = 'bbbbbbbbbbbbbbbb'
/** A panel whose user resource offers "View as" (`view_as`), as Lena or (`viewing`) as Mia. */
function m18bSchema({ viewing = false, readOnly = true } = {}) {
  const schema = manifest({
    fields: [field('id', { type: 'integer' }, { writable: false }), field('name', { type: 'string' })],
    actor: viewing
      ? { id: 'user:3', display_name: 'Mia Moreau', roles: ['moderator'], is_admin: false, can_manage_tokens: false, can_impersonate: false, impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: readOnly, expires_at: new Date(Date.now() + 42 * 60_000 - 1000).toISOString() } }
      : { id: 'user:2', display_name: 'Lena Lambert', can_impersonate: true, impersonated_by: null, impersonation: null },
  })
  Object.assign(schema.resources[0], { slug: 'users', label: 'User', plural_label: 'Users', title_field: 'name', view_as: viewing ? undefined : { read_only: readOnly } })
  schema.identity = viewing ? M18B_AS_MIA : M18B_ADMIN
  return schema
}
const m18bPeople = (extra = {}) => ({ body: { data: [{ id: 1, name: 'Ada Admin' }, { id: 3, name: 'Mia Moreau' }], page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {}, impersonatable: ['3'], ...extra } })
const reloadsOf = (app) => app.dom.window.__backroomReloads ?? 0
const navigationsOf = (app) => app.dom.window.__backroomNavigations ?? []
const identityOf = (app, method, prefix) => app.headers.find((entry) => entry.method === method && entry.path.startsWith(prefix))?.headers['X-Backroom-Identity']

test('every session request carries the identity, and a URL the browser loads carries it in the query', async () => {
  const schema = m17FileSchema()
  schema.identity = M18B_ADMIN
  const app = await mount('/resources/articles', schema, (method, path) =>
    isRows(path) ? { body: { data: [{ id: 1, title: 'A', image: m17Image }, { id: 2, title: 'B', image: { ...m17Image, url: 'https://cdn.example/b.png' } }], page: 1, per_page: 25, total: 2, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path),
  { bootstrap: { identity: M18B_ADMIN } })
  assert.equal(identityOf(app, 'GET', '/resources/articles'), M18B_ADMIN)
  const images = app.$$('tbody img[data-file-thumb]')
  assert.equal(images[0].getAttribute('src'), `/admin/api/v2/resources/articles/records/1/files/image?v=abc123&identity=${M18B_ADMIN}`)
  assert.equal(images[1].getAttribute('src'), 'https://cdn.example/b.png', 'another origin gets no identity')
  // The export link (a full-page GET) carries it too; the More menu still offers it.
  await app.click(app.$('button[aria-label="More"]'))
  assert.ok(app.$$('[role=menuitem]').some((item) => item.textContent.includes('Export CSV')))
})

test('a 409 identity_changed forgets the stored schema and reloads; a stale schema identity reloads once, then shows the error', async () => {
  const app = await mount('/resources/articles', { ...manifest({ fields: [field('id', { type: 'integer' })] }), identity: M18B_ADMIN }, (method, path) =>
    isRows(path) ? { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'You started or stopped viewing as someone else. Reload the page.' } } } : incidental(method, path),
  { bootstrap: { identity: M18B_ADMIN }, before: (window) => window.sessionStorage.setItem('backroom:main:schema', '{}') })
  assert.equal(reloadsOf(app), 1, 'one reset, however many reads were refused')
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:main:schema'), null)

  const stale = await mount('/', { ...manifest({ fields: [] }), identity: M18B_AS_MIA }, incidental, { bootstrap: { identity: M18B_ADMIN } })
  assert.equal(reloadsOf(stale), 1)
  assert.ok(stale.$('aside') === null, 'nothing mounts for another identity')
  assert.equal(stale.dom.window.sessionStorage.getItem('backroom:main:identity-retry'), '1')
  const again = await mount('/', { ...manifest({ fields: [] }), identity: M18B_AS_MIA }, incidental, {
    bootstrap: { identity: M18B_ADMIN },
    before: (window) => window.sessionStorage.setItem('backroom:main:identity-retry', '1'),
  })
  assert.equal(reloadsOf(again), 0, 'never a loop')
  assert.match(again.dom.window.document.body.textContent, /another identity/)
})

test('another tab announcing a different identity reloads this one; its own identity, or another panel, does not', async () => {
  const app = await mount('/', m18bSchema(), incidental, { bootstrap: { identity: M18B_ADMIN } })
  const channel = app.channels.find((candidate) => candidate.name === 'backroom')
  assert.ok(channel, 'the tab listens')
  const say = (data) => channel.dispatchEvent(new app.dom.window.MessageEvent('message', { data }))
  say({ apiBase: '/admin/api/v2', identity: M18B_ADMIN })
  say({ apiBase: '/other/api/v2', identity: M18B_AS_MIA })
  assert.equal(reloadsOf(app), 0)
  say({ apiBase: '/admin/api/v2', identity: M18B_AS_MIA })
  assert.equal(reloadsOf(app), 1)
})

test('"View as" is in the row menu for the ids the list names, confirms, starts with the record id, and reloads home', async () => {
  const app = await mount('/resources/users', m18bSchema(), (method, path) => {
    if (method === 'POST' && path === '/impersonation') return { body: { identity: M18B_AS_MIA } }
    return isRows(path, 'users') ? m18bPeople() : incidental(method, path)
  }, { bootstrap: { identity: M18B_ADMIN } })
  const menuOf = async (index) => {
    await app.click(app.$$('tbody tr')[index].querySelector('button[aria-label="Open row menu"]'))
    return app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  }
  assert.ok(!(await menuOf(0)).includes('View as this person'), 'never for Ada')
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(100)
  assert.ok((await menuOf(1)).includes('View as this person'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'View as this person'))
  assert.match(app.dom.window.document.body.textContent, /View the panel as Mia Moreau\?/)
  assert.match(app.dom.window.document.body.textContent, /Changes are off while you do/)
  await app.click(app.button('View as'))
  const started = app.headers.find((entry) => entry.method === 'POST' && entry.path === '/impersonation')
  assert.equal(started.headers['X-Backroom-Identity'], M18B_ADMIN, 'bound to its screen')
  assert.deepEqual(app.writes().map((call) => [call.method, call.path, call.body]), [['POST', '/impersonation', { record_id: '3' }]])
  assert.deepEqual(navigationsOf(app), ['/admin'])
  assert.deepEqual(app.posted, [{ apiBase: '/admin/api/v2', identity: M18B_AS_MIA }])
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:main:impersonation-return'), '/admin/resources/users')
})

test('laravel-rust 0.3: "View as" and Stop with a stale CSRF token ask for a reload, never show the mismatch', async () => {
  const expired = /This page has expired\. Reload it and try again\./
  const start = await mount('/resources/users', m18bSchema(), (method, path) => {
    if (method === 'POST' && path === '/impersonation') return csrfMismatch
    return isRows(path, 'users') ? m18bPeople() : incidental(method, path)
  }, { bootstrap: { identity: M18B_ADMIN } })
  await start.click(start.$$('tbody tr')[1].querySelector('button[aria-label="Open row menu"]'))
  await start.click(start.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'View as this person'))
  await start.click(start.button('View as'))
  await sleep(100)
  assert.match(toastTexts(start).join('|'), expired)
  assert.doesNotMatch(start.dom.window.document.body.textContent, /CSRF token mismatch/)
  assert.deepEqual(navigationsOf(start), [], 'nothing started')

  const stop = await mount('/', m18bSchema({ viewing: true }), (method, path) => (method === 'DELETE' && path === '/impersonation' ? csrfMismatch : incidental(method, path)), { bootstrap: { identity: M18B_AS_MIA } })
  await stop.click(stop.button('Stop'))
  await sleep(100)
  assert.match(toastTexts(stop).join('|'), expired)
  assert.doesNotMatch(stop.dom.window.document.body.textContent, /CSRF token mismatch/)
  assert.equal(reloadsOf(stop), 0)
})

test('the record header offers "View as" when the record allows it, in a "more" slot the user resource always keeps', async () => {
  const schema = m18bSchema()
  Object.assign(schema.resources[0].capabilities, { update: false, delete: false })
  let allowed = true
  const app = await mount('/resources/users/records/3', schema, (method, path) =>
    path === '/resources/users/records/3' ? { body: { data: { id: 3, name: 'Mia Moreau' }, version: 'v1', can_impersonate: allowed, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  await app.click(app.$('[data-record-actions] button[aria-label="More"]'))
  assert.ok(app.$$('[role=menuitem]').some((item) => item.textContent.includes('View as this person')))
  allowed = false
  const other = await mount('/resources/users/records/3', schema, (method, path) =>
    path === '/resources/users/records/3' ? { body: { data: { id: 3, name: 'Mia Moreau' }, version: 'v1', can_impersonate: false, labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path))
  assert.ok(other.$('[data-record-actions] [data-more-slot]') || other.$('[data-record-actions] button[aria-label="More"]'), 'the slot keeps its box')
})

test('the banner is in the first paint with the person, read-only and the minutes; Stop ends it and returns to the start page', async () => {
  const app = await mount('/resources/users', m18bSchema({ viewing: true }), (method, path) => {
    if (method === 'DELETE' && path === '/impersonation') return { body: { identity: M18B_ADMIN } }
    return isRows(path, 'users') ? m18bPeople({ impersonatable: undefined }) : incidental(method, path)
  }, { bootstrap: { identity: M18B_AS_MIA }, before: (window) => window.sessionStorage.setItem('backroom:main:impersonation-return', '/admin/resources/articles') })
  const banner = app.$('[data-impersonation]')
  assert.ok(banner)
  assert.match(banner.textContent, /You're viewing as Mia Moreau\s*· read-only/)
  assert.match(app.$('[data-minutes-left]').textContent, /^42 min left$/)
  assert.ok(app.$('[data-impersonation] + header'), 'above the header')
  assert.ok(app.$('a[href="/admin/tokens"]') === null, 'no tokens while viewing as someone')
  // No CSV export while viewing as someone.
  assert.ok(app.$('button[aria-label="More"]') === null)
  await app.click(app.button('Stop'))
  assert.equal(identityOf(app, 'DELETE', '/impersonation'), M18B_AS_MIA)
  assert.deepEqual(navigationsOf(app), ['/admin/resources/articles'])
  assert.deepEqual(app.posted, [{ apiBase: '/admin/api/v2', identity: M18B_ADMIN }])
})

test('a read-only refusal shows its toast; a 409 to Stop resets and reloads too', async () => {
  const schema = m18bSchema({ viewing: true })
  const app = await mount('/resources/users', schema, (method, path) => {
    if (method === 'DELETE' && path.startsWith('/resources/users/records/')) return { status: 403, body: { error: { code: 'forbidden', key: 'impersonation.read_only', params: {}, message: 'Changes are off while you view as someone else.' } } }
    if (method === 'DELETE' && path === '/impersonation') return { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'Reload.' } } }
    return isRows(path, 'users') ? m18bPeople() : incidental(method, path)
  }, { bootstrap: { identity: M18B_AS_MIA } })
  // A delete isn't held back in the page: the server's refusal is what the person sees.
  await deleteFirstRow(app)
  await sleep(150)
  assert.match(app.dom.window.document.body.textContent, /Changes are off while viewing as Mia Moreau/)
  await app.click(app.button('Stop'))
  assert.equal(reloadsOf(app), 1)
  assert.deepEqual(navigationsOf(app), [], 'a 409 reloads this page')
})

/** The users' create or edit form, as Mia, with a text, a long text and a yes/no field. */
async function m18bForm(path, readOnly) {
  const schema = m18bSchema({ viewing: true, readOnly })
  schema.resources[0].fields.push(field('bio', { type: ['string', 'null'] }, { kind: 'text' }), field('active', { type: 'boolean' }))
  schema.resources[0].preview_changes = true
  const mia = { id: 3, name: 'Mia Moreau', bio: 'Plays the oboe.', active: true }
  return mount(path, schema, (method, at, body) => {
    if (method === 'PATCH') return { body: written({ ...mia, ...body }) }
    if (method === 'POST' && at === '/resources/users') return { status: 201, body: written({ ...mia, ...body }) }
    return at === '/resources/users/records/3' ? { body: { data: mia, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, at)
  }, { bootstrap: { identity: M18B_AS_MIA } })
}

test('A read-only session: the edit and create forms show every value read-only, Save and Preview say why they are off, and nothing is sent', async () => {
  for (const path of ['/resources/users/records/3/edit', '/resources/users/new']) {
    const app = await m18bForm(path, true)
    const [name, bio, active] = ['name', 'bio', 'active'].map((one) => app.fieldInput(one))
    for (const text of [name, bio]) {
      assert.equal(text.readOnly, true, `${path}: ${text.name}`)
      assert.equal(text.disabled, false, `${path}: ${text.name} stays focusable and selectable`)
      assert.equal(text.getAttribute('aria-readonly'), 'true')
    }
    if (path.endsWith('/edit')) assert.equal(name.value, 'Mia Moreau')
    assert.equal(active.disabled, true, 'a checkbox has no read-only state')
    // Save (or Create) and Preview.
    const submits = app.$$('form button[type=submit]')
    assert.equal(submits.length, 2, `${path}: ${submits.map((one) => one.textContent.trim()).join('|')}`)
    for (const button of submits) {
      const label = button.textContent.trim()
      assert.equal(button.disabled, true, `${path}: ${label}`)
      const reason = app.$(`[id="${button.getAttribute('aria-describedby')}"]`)
      assert.match(reason?.textContent ?? '', /Changes are off while you view as someone else, so this form can't be saved\./)
    }
    assert.equal(app.button('Cancel').disabled, false, 'Cancel still leaves')
    await app.type(name, 'Mia M.')
    await app.submit()
    await sleep(150)
    assert.deepEqual(app.writes().filter((call) => call.path.startsWith('/resources/users')), [], `${path}: no write`)
  }
})

test('A session that may write: the same forms are editable and save', async () => {
  for (const path of ['/resources/users/records/3/edit', '/resources/users/new']) {
    const app = await m18bForm(path, false)
    const name = app.fieldInput('name')
    assert.equal(name.readOnly, false)
    assert.equal(name.disabled, false)
    assert.equal(app.fieldInput('active').disabled, false)
    assert.ok(app.$('[data-read-only-reason]') === null)
    const save = app.$$('form button[type=submit]').find((button) => !button.hasAttribute('data-submit'))
    assert.equal(save.disabled, false)
    assert.equal(save.getAttribute('aria-describedby'), null)
    await app.type(name, 'Mia M.')
    await app.submit()
    await sleep(150)
    const sent = app.writes().filter((call) => call.path.startsWith('/resources/users'))
    assert.equal(sent.length, 1, path)
    assert.equal(sent[0].body.name, 'Mia M.')
  }
})

test('A read-only session: a writing action says why it can\'t run instead of showing its form; a read-only action, or any action in a session that may write, opens its form', async () => {
  const input = { type: 'object', properties: { note: { type: 'string', title: 'Note' } }, required: ['note'] }
  for (const [label, sideEffect, readOnly, refused] of [['Publish', 'mutating', true, true], ['Peek', 'read_only', true, false], ['Publish', 'mutating', false, false]]) {
    const schema = m18bSchema({ viewing: true, readOnly })
    const name = label.toLowerCase()
    schema.resources[0].actions = [actionEntry({ name, label, side_effect: sideEffect, target: 'records', placement: ['detail'], primary: true, input_schema: input })]
    const app = await mount('/resources/users/records/3', schema, (method, at) =>
      at.startsWith('/resources/users/records/3') ? { body: { data: { id: 3, name: 'Mia Moreau' }, version: 'v1', labels: {}, actions: { [name]: null } } } : incidental(method, at),
    { bootstrap: { identity: M18B_AS_MIA } })
    const button = app.$$('main button').find((candidate) => candidate.textContent.trim() === label)
    assert.ok(button, app.$$('main button').map((candidate) => candidate.textContent.trim()).join('|'))
    await app.click(button)
    const dialog = app.$('[role=dialog]')
    const what = `${label} (${sideEffect}, read-only session: ${readOnly})`
    if (refused) {
      assert.match(dialog.textContent, /Changes are off while you view as someone else, so this action can't run\./, what)
      assert.ok(dialog.querySelector('form') === null, `${what}: no form that could only fail`)
    } else {
      assert.ok(dialog.querySelector('form'), what)
      assert.doesNotMatch(dialog.textContent, /Changes are off/, what)
    }
  }
})

/** Mia's edit form with a comma-separated list, tags and a Markdown field. */
async function m18bShapes(readOnly) {
  const schema = m18bSchema({ viewing: true, readOnly })
  schema.resources[0].fields.push(
    field('aliases', { type: 'array', items: { type: 'string' } }),
    field('labels', { type: 'array', items: { type: 'string' } }, { kind: 'tags' }),
    field('notes', { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' } }),
  )
  const mia = { id: 3, name: 'Mia Moreau', aliases: ['oboe', 'flute'], labels: ['alto'], notes: 'Hi' }
  return mount('/resources/users/records/3/edit', schema, (method, at) =>
    at === '/resources/users/records/3' ? { body: { data: mia, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : incidental(method, at),
  { bootstrap: { identity: M18B_AS_MIA } })
}

test('A read-only session: a scripted change edits no list or tag, and the Markdown box is muted; a session that may write keeps both', async () => {
  for (const readOnly of [true, false]) {
    const app = await m18bShapes(readOnly)
    const what = readOnly ? 'read-only' : 'may write'
    const aliases = app.$('[data-field=aliases] input')
    await app.type(aliases, 'piccolo')
    assert.equal(aliases.value, readOnly ? 'oboe, flute' : 'piccolo', what)
    assert.match(app.$('[data-field=labels]').textContent, /alto/, what)
    assert.equal(app.$('[data-field=labels] input') === null, readOnly, `${what}: the box to add a tag`)
    const notes = app.$('[data-field=notes] textarea')
    assert.equal(notes.readOnly, readOnly, what)
    assert.equal(notes.classList.contains('bg-muted'), readOnly, what)
  }
})

/** The ops page as Mia: the settings section, and an inline form shared by `actions`. */
async function m18bPage(readOnly, actions) {
  const schema = m17PageSchema([m17Section(), { kind: 'actions', id: 'quick', label: 'Quick', inline: true, actions }])
  Object.assign(schema, { actor: m18bSchema({ viewing: true, readOnly }).actor, identity: M18B_AS_MIA })
  return mount('/pages/ops', schema, (method, path) =>
    path === '/pages/ops/sections/settings' ? { body: m17Settings() } : incidental(method, path),
  { bootstrap: { identity: M18B_AS_MIA } })
}

test('A read-only session: a page\'s record section is read-only, and its inline form refuses the actions the server would, saying why; a session that may write keeps both', async () => {
  const check = m27PageAction('check', 'Check', { side_effect: 'read_only' })
  const recount = m27PageAction('recount', 'Recount', { side_effect: 'read_only', queued: { timeout_seconds: 60 } })
  const review = m27PageAction('review', 'Review', { side_effect: 'read_only', approval: { by: ['admin'], ttl_seconds: 3600 } })
  const publish = m27PageAction('publish', 'Publish')
  for (const readOnly of [true, false]) {
    const what = readOnly ? 'read-only' : 'may write'
    const app = await m18bPage(readOnly, [check, recount, review, publish])
    const section = app.$('[data-section="settings"]')
    assert.equal(section.querySelector('input[name=shop_name]').readOnly, readOnly, what)
    const save = [...section.querySelectorAll('button[type=submit]')]
    assert.equal(save.length, 1, what)
    assert.equal(save[0].disabled, readOnly, what)
    const inline = app.$('[data-section="quick"]')
    const buttons = Object.fromEntries([...inline.querySelectorAll('button[type=submit]')].map((button) => [button.textContent, button]))
    assert.deepEqual(Object.keys(buttons), ['Check', 'Recount', 'Review', 'Publish'])
    assert.equal(buttons.Check.disabled, false, `${what}: a read-only check runs`)
    assert.equal(inline.querySelector('input').readOnly, false, `${what}: its input takes typing`)
    for (const refused of ['Recount', 'Review', 'Publish']) {
      assert.equal(buttons[refused].disabled, readOnly, `${what}: ${refused}`)
      const reason = inline.querySelector(`[id="${buttons[refused].getAttribute('aria-describedby')}"]`)
      if (readOnly) assert.match(reason?.textContent ?? '', /Changes are off while you view as someone else, so this action can't run\./, refused)
    }
    if (!readOnly) assert.ok(inline.querySelector('[data-read-only-reason]') === null)
  }
  // A submit with no button (a script's) runs the first action: refused, it opens nothing.
  const first = await m18bPage(true, [publish, check])
  await first.type(first.$('[data-section="quick"] input'), 'Rush')
  first.$('[data-section="quick"] form').dispatchEvent(new first.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(100)
  assert.ok(first.$('[role=dialog]') === null)
  // Every action refused: the inline form is read-only too, and Tab leaves its code field.
  const script = { type: 'object', properties: { note: { type: 'string', title: 'Note' }, script: { type: 'string', title: 'Script', 'x-admin': { kind: 'code' } } }, required: ['note'] }
  for (const readOnly of [true, false]) {
    const what = readOnly ? 'read-only' : 'may write'
    const app = await m18bPage(readOnly, [m27PageAction('publish', 'Publish', { input_schema: script })])
    const inline = app.$('[data-section="quick"]')
    assert.equal(inline.querySelector('input').readOnly, readOnly, what)
    assert.equal(inline.querySelector('button[type=submit]').disabled, readOnly, what)
    if (readOnly) assert.match(inline.querySelector('[data-read-only-reason]').textContent, /so this action can't run\./)
    const code = inline.querySelector('textarea')
    const tab = new app.dom.window.KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    assert.equal(code.dispatchEvent(tab), readOnly, `${what}: Tab moves on only from a field that takes no typing`)
    await sleep(30)
    assert.equal(code.value.includes('\t'), !readOnly, what)
  }
})

test('A read-only session: a page element is told its section can\'t be edited, and its save refuses without a request; a session that may write saves', async () => {
  for (const readOnly of [true, false]) {
    const what = readOnly ? 'read-only' : 'may write'
    const schema = m32PageSchema({ tabs: undefined })
    Object.assign(schema, { actor: m18bSchema({ viewing: true, readOnly }).actor, identity: M18B_AS_MIA })
    const app = await mount('/pages/ops', schema, m32PageApi({ patch: () => ({ body: { ...m17Settings({ data: { shop_name: 'Cups', note: '' }, version: 's2' }), abilities: { update: true } } }) }), { bootstrap: m32Boot(['ext-page'], { identity: M18B_AS_MIA }), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
    await m32Until(() => app.$('ext-page')?.values.sections?.settings?.data)
    const settings = () => app.$('ext-page').values.sections.settings
    assert.equal(settings().editable, !readOnly, what)
    const saved = await settings().save({ shop_name: 'Cups' })
    await sleep(50)
    assert.equal(app.writes().filter((call) => call.method === 'PATCH').length, readOnly ? 0 : 1, what)
    if (readOnly) {
      assert.equal(saved, null)
      assert.equal(settings().error?.key, 'impersonation.read_only')
      assert.match(settings().error?.message ?? '', /Changes are off while you view as someone else/)
    } else assert.equal(saved?.version, 's2', what)
  }
})

test('A read-only session: a file field\'s element is read-only, and its host.upload refuses without sending the file; a session that may write uploads', async () => {
  for (const readOnly of [true, false]) {
    const what = readOnly ? 'read-only' : 'may write'
    const schema = m17FileSchema()
    schema.resources[0].fields[2]['x-admin'].element = 'ext-file'
    Object.assign(schema, { actor: m18bSchema({ viewing: true, readOnly }).actor, identity: M18B_AS_MIA })
    const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
      if (method === 'POST' && path === '/uploads') return { status: 201, body: { upload: 'upl_new', name: 'new.png', type: 'image/png', size: 3, expires_at: '2030-01-01T00:00:00Z' } }
      if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
      return incidental(method, path)
    }, { bootstrap: m32Boot(['ext-file'], { identity: M18B_AS_MIA }), before: (window) => m32Define(window, 'ext-file', M32_FIELD_PROPS) })
    await m32Until(() => app.$('ext-file')?.values.host)
    const el = app.$('ext-file')
    assert.equal(el.values.readOnly, readOnly, what)
    const outcome = await el.values.host.upload(new File(['xyz'], 'new.png', { type: 'image/png' })).then((receipt) => receipt, (error) => error)
    assert.equal(app.calls.filter((call) => call.path === '/uploads').length, readOnly ? 0 : 1, what)
    if (readOnly) assert.deepEqual([outcome?.name, outcome?.code], ['HostError', 'unavailable'])
    else assert.equal(outcome?.upload, 'upl_new', what)
  }
})

test('A read-only session: an action the server runs only outside it (queued, sent for approval, revealing a secret, taking a file) says why before its form', async () => {
  const input = { type: 'object', properties: { note: { type: 'string', title: 'Note' } }, required: ['note'] }
  const file = { type: 'object', properties: { doc: { type: 'string', title: 'Doc', 'x-admin': { kind: 'file', target: '@attach.doc' } } } }
  for (const [label, extra] of [['Recount', { queued: { timeout_seconds: 60 } }], ['Review', { approval: { by: ['admin'], ttl_seconds: 3600 } }], ['Reveal', { reveals: true }], ['Attach', { input_schema: file }]]) {
    const schema = m18bSchema({ viewing: true, readOnly: true })
    const name = label.toLowerCase()
    schema.resources[0].actions = [actionEntry({ name, label, side_effect: 'read_only', target: 'records', placement: ['detail'], primary: true, input_schema: input, ...extra })]
    const app = await mount('/resources/users/records/3', schema, (method, at) =>
      at.startsWith('/resources/users/records/3') ? { body: { data: { id: 3, name: 'Mia Moreau' }, version: 'v1', labels: {}, actions: { [name]: null } } } : incidental(method, at),
    { bootstrap: { identity: M18B_AS_MIA } })
    await app.click(app.$$('main button').find((candidate) => candidate.textContent.trim() === label))
    const dialog = app.$('[role=dialog]')
    assert.match(dialog.textContent, /so this action can't run\./, label)
    assert.ok(dialog.querySelector('form') === null, label)
  }
})

test('sign-out stops viewing as someone first, then signs out', async () => {
  const app = await mount('/', m18bSchema({ viewing: true }), (method, path) =>
    path === '/logout' ? { body: {} } : method === 'DELETE' ? { body: { identity: M18B_ADMIN } } : incidental(method, path),
  { bootstrap: { identity: M18B_AS_MIA, logoutUrl: '/logout' } })
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('Mia Moreau')))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  assert.deepEqual(app.writes().map((call) => `${call.method} ${call.path}`), ['DELETE /impersonation', 'POST /logout'])
  assert.equal(identityOf(app, 'POST', '/logout'), M18B_AS_MIA)
})

test('a sign-out that fails after Stop tells other tabs the new identity; a 409 Stop resets too', async () => {
  for (const [stop, expected] of [[{ body: { identity: M18B_ADMIN } }, [{ apiBase: '/admin/api/v2', identity: M18B_ADMIN }]], [{ status: 409, body: { error: { code: 'identity_changed', message: 'changed' } } }, []]]) {
    const app = await mount('/', m18bSchema({ viewing: true }), (method, path) =>
      path === '/logout' ? { status: 500, body: {} } : method === 'DELETE' ? stop : incidental(method, path),
    { bootstrap: { identity: M18B_AS_MIA, logoutUrl: '/logout' } })
    await app.click(app.$$('aside button').find((button) => button.textContent.includes('Mia Moreau')))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
    await sleep(50)
    assert.deepEqual(app.writes().map((call) => `${call.method} ${call.path}`), ['DELETE /impersonation', 'POST /logout'])
    assert.equal(reloadsOf(app), 1, 'this screen is no longer the session\'s')
    assert.deepEqual(app.posted, expected)
  }
})

test('the audit names the admin acting as the person, and the lifecycle rows read as sentences', async () => {
  const names = { human: { 'user:2': 'Lena Lambert', 'user:3': 'Mia Moreau' }, agent: {}, service: {} }
  const rows = [
    auditRow({ id: 'i1', actor_id: 'user:3', actor_kind: 'human', impersonator_id: 'user:2', surface: 'web' }),
    auditRow({ id: 'i2', event: 'impersonation.stopped', actor_id: 'user:2', actor_kind: 'human', surface: 'web', resource_slug: null, subject_id: null, subject_title: null, record_id: null, before: null, after: { target: 'user:3', impersonation: 'r1', minutes: 12 } }),
    auditRow({ id: 'i3', event: 'impersonation.ended', actor_id: 'user:2', actor_kind: 'human', surface: 'web', resource_slug: null, subject_id: null, subject_title: null, record_id: null, before: null, after: { target: 'user:3', impersonation: 'r0', minutes: 60, reason: 'ttl' } }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 3, actors: names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /Lena Lambert acting as Mia Moreau changed title on Hello, backroom/)
  assert.match(lines[1], /Lena Lambert stopped viewing as Mia Moreau after 12 minutes/)
  assert.match(lines[2], /Lena Lambert's view as Mia Moreau ended: time ran out/)
  await app.click(app.$$('main section li')[0])
  const sheet = app.$('[role=dialog]').textContent
  assert.match(sheet, /Lena Lambert.*acting as.*Mia Moreau/)
})

test('uploads and the language choice carry the identity; a page restored from history reloads', async () => {
  const schema = { ...m17FileSchema(), identity: M18B_ADMIN }
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
    if (method === 'POST' && path === '/uploads') return { status: 201, body: { upload: 'upl_new', name: 'new.png', type: 'image/png', size: 3, expires_at: '2026-12-06T00:00:00Z' } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    if (path === '/admin/lang/ru.test.json') return { body: ruCatalog() }
    if (path === '/locale') return { status: 204, body: '' }
    return incidental(method, path)
  }, { bootstrap: { ...ruBootstrap, identity: M18B_ADMIN } })
  await m17Choose(app, 'new.png')
  await sleep(100)
  assert.equal(identityOf(app, 'POST', '/uploads'), M18B_ADMIN)
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('user:1')))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'English'))
  assert.equal(identityOf(app, 'POST', '/locale'), M18B_ADMIN)
  const before = reloadsOf(app)
  app.dom.window.dispatchEvent(new app.dom.window.PageTransitionEvent('pageshow', { persisted: true }))
  assert.equal(reloadsOf(app), before + 1)
})

test('an approval refused because the viewer is someone viewed as says so, worded by its code', async () => {
  const row = m11Approval('a1', { decision: { can_decide: false, reason: 'SERVER WORDS', reason_code: 'impersonating' } })
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: row, actors: NO_ACTORS } : { data: [row], actors: NO_ACTORS } }))
  assert.equal(app.button('Approve and run'), undefined)
  assert.match(app.$('[aria-label=Request]').textContent, /You can't decide while viewing as someone else\./)
})

test('a manifest revalidated for another identity resets instead of rendering it', async () => {
  let identity = M18B_AS_MIA
  const app = await mount('/', () => ({ ...m18bSchema({ viewing: true }), identity }), incidental, { bootstrap: { identity: M18B_AS_MIA } })
  assert.ok(app.$('[data-impersonation]'))
  identity = M18B_ADMIN
  // A revocation revalidates `/schema` (the reloader the app installs).
  app.dom.window.__backroomCache.revoke('item:none')
  await sleep(200)
  assert.equal(reloadsOf(app), 1)
  assert.ok(app.$('[data-impersonation]'), "the old screen stays until the reload, never the admin's manifest under Mia's identity")
})

test('Stop keeps the page to return to when it fails; a banner keeps "read-only" beside a long name', async () => {
  let fail = true
  const schema = m18bSchema({ viewing: true })
  schema.actor.display_name = 'Maximiliana Constantinopolous-Wetherby the Third of Somewhere'
  const app = await mount('/', schema, (method, path) => {
    if (method === 'DELETE' && path === '/impersonation') return fail ? { status: 503, body: { error: { code: 'busy', message: 'Busy.' } } } : { body: { identity: M18B_ADMIN } }
    return incidental(method, path)
  }, { bootstrap: { identity: M18B_AS_MIA }, before: (window) => window.sessionStorage.setItem('backroom:main:impersonation-return', '/admin/resources/articles?page=2') })
  const banner = app.$('[data-impersonation]')
  const readOnly = [...banner.querySelectorAll('span')].find((span) => span.textContent.includes('read-only'))
  assert.ok(readOnly && !readOnly.closest('.truncate'), 'never inside the truncating box')
  await app.click(app.button('Stop'))
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:main:impersonation-return'), '/admin/resources/articles?page=2')
  fail = false
  await app.click(app.button('Stop'))
  assert.deepEqual(navigationsOf(app), ['/admin/resources/articles?page=2'])
})

// ── Viewing another panel as someone ────────────────────────────────────────────────────────────

const M26B_AS_SAM = 'cccccccccccccccc'
const M26B_PORTAL = { panel: 'portal', name: 'Customer portal', url: '/portal', minutes: 60 }
/** The portal (T) as Sam, viewed from `main`: its banner names the portal and where the admin came from. */
function m26bViewing() {
  const schema = m18bSchema({ viewing: true })
  schema.actor.display_name = 'Sam Customer'
  schema.actor.impersonation.from = { panel: 'main', name: 'Backroom demo', url: '/admin' }
  schema.identity = M26B_AS_SAM
  return schema
}
const m26bPortal = { identity: M26B_AS_SAM, panel: 'portal', brand: 'Customer portal' }
const m26bReturn = (path, identity = M26B_AS_SAM) => (window) => window.sessionStorage.setItem('backroom:portal:impersonation-return', JSON.stringify({ path, identity }))

test('the record menu lists "View as in {panel}" beside "View as", confirms read-only with the minutes, and opens the portal', async () => {
  const app = await mount('/resources/users/records/3?tab=activity', m18bSchema(), (method, path) => {
    if (method === 'POST' && path === '/impersonation') return { body: { identity: M26B_AS_SAM, panel: 'portal', url: '/portal', api_base: '/portal/api/v2' } }
    return path === '/resources/users/records/3' ? { body: { data: { id: 3, name: 'Sam Customer' }, version: 'v1', can_impersonate: true, view_as_in: [M26B_PORTAL], labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)
  }, { bootstrap: { identity: M18B_ADMIN } })
  await app.click(app.$('[data-record-actions] button[aria-label="More"]'))
  const items = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  assert.deepEqual(items.slice(items.indexOf('View as this person'), items.indexOf('View as this person') + 2), ['View as this person', 'View as in Customer portal'], 'flat items, in order')
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'View as in Customer portal'))
  const text = app.dom.window.document.body.textContent
  assert.match(text, /View Customer portal as Sam Customer\?/)
  assert.match(text, /Read-only · ends in 60 minutes\./, 'a title and a note')
  assert.doesNotMatch(text, /saved as theirs/, 'never mentions writes')
  await app.click(app.button('View as'))
  assert.deepEqual(app.writes().map((call) => [call.method, call.path, call.body]), [['POST', '/impersonation', { record_id: '3', panel: 'portal' }]])
  assert.equal(identityOf(app, 'POST', '/impersonation'), M18B_ADMIN)
  assert.deepEqual(JSON.parse(app.dom.window.sessionStorage.getItem('backroom:portal:impersonation-return')), { path: '/admin/resources/users/records/3?tab=activity', identity: M26B_AS_SAM })
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:main:impersonation-return'), null, 'this panel keeps no way back')
  assert.deepEqual(app.posted, [{ apiBase: '/portal/api/v2', identity: M26B_AS_SAM }], "the portal's tabs reload as the view")
  assert.deepEqual(navigationsOf(app), ['/portal'])
  assert.equal(reloadsOf(app), 1, 'this tab only navigates')
})

test('the menu shows for a cross entry alone; a 409 "already" names the panel and opens it', async () => {
  const app = await mount('/resources/users/records/3', m18bSchema(), (method, path) => {
    if (method === 'POST' && path === '/impersonation') return { status: 409, body: { error: { code: 'conflict', key: 'impersonation.already', params: {}, message: 'Already viewing.' } } }
    return path === '/resources/users/records/3' ? { body: { data: { id: 3, name: 'Sam Customer' }, version: 'v1', can_impersonate: false, view_as_in: [M26B_PORTAL], labels: {}, actions: RECORD_ACTIONS } } : incidental(method, path)
  }, { bootstrap: { identity: M18B_ADMIN } })
  await app.click(app.$('[data-record-actions] button[aria-label="More"]'))
  const items = app.$$('[role=menuitem]').map((item) => item.textContent.trim())
  assert.ok(!items.includes('View as this person'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim() === 'View as in Customer portal'))
  await app.click(app.button('View as'))
  assert.match(app.dom.window.document.body.textContent, /You're already viewing Customer portal as someone\. Open it to stop that view first\./)
  await app.click(app.button('Open'))
  assert.deepEqual(navigationsOf(app), ['/portal'])
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:portal:impersonation-return'), null)
})

test('the banner names the portal; a narrow screen drops the name first, then "read-only"', async () => {
  const app = await mount('/', m26bViewing(), incidental, { bootstrap: m26bPortal })
  const banner = app.$('[data-impersonation]')
  assert.equal(app.$('[data-banner-cross]').textContent, 'Viewing Customer portal as Sam Customer')
  assert.match(app.$('[data-banner-cross]').className, /max-sm:hidden/, 'the panel name goes first on a narrow screen')
  assert.ok([...banner.querySelectorAll('span')].some((span) => /sm:hidden/.test(span.className) && !/max-sm/.test(span.className) && span.textContent === "You're viewing as Sam Customer"))
  assert.match(app.$('[data-banner-read-only]').className, /max-\[359px\]:hidden/, 'then read-only')
  assert.match(app.$('[data-minutes-left]').textContent, /^42 min left$/)
})

test('Stop on the portal goes back to the stored page, and tells the tabs showing that view where', async () => {
  const app = await mount('/', m26bViewing(), (method, path) =>
    method === 'DELETE' && path === '/impersonation' ? { body: { identity: '', return: '/admin' } } : incidental(method, path),
  { bootstrap: m26bPortal, before: m26bReturn('/admin/resources/users/records/3') })
  await app.click(app.button('Stop'))
  assert.equal(identityOf(app, 'DELETE', '/impersonation'), M26B_AS_SAM)
  assert.deepEqual(navigationsOf(app), ['/admin/resources/users/records/3'])
  assert.deepEqual(app.posted, [{ apiBase: '/admin/api/v2', identity: '', ended: M26B_AS_SAM, return: '/admin' }])
  assert.equal(app.dom.window.sessionStorage.getItem('backroom:portal:impersonation-return'), null)
})

test("Stop ignores a stored page that is stale or another origin's, then falls back to the reply's way back and the source page", async () => {
  const cases = [
    [m26bReturn('/admin/resources/users/records/3', 'dddddddddddddddd'), '/admin', '/admin'],
    [m26bReturn('//evil.example/x'), '/admin', '/admin'],
    [m26bReturn('/\\evil.example/x'), '/admin', '/admin'],
    [undefined, null, '/admin'],
    [undefined, 'https://evil.example/', '/admin'],
  ]
  for (const [before, back, expected] of cases) {
    const schema = m26bViewing()
    schema.actor.impersonation.from.url = '/admin'
    const app = await mount('/', schema, (method, path) =>
      method === 'DELETE' && path === '/impersonation' ? { body: { identity: '', return: back } } : incidental(method, path),
    { bootstrap: m26bPortal, before })
    await app.click(app.button('Stop'))
    assert.deepEqual(navigationsOf(app), [expected], JSON.stringify([back, expected]))
  }
})

test('a Stop announced on the channel moves only the tabs showing the view that ended', async () => {
  for (const [identity, expected] of [[M26B_AS_SAM, ['/admin/resources/users/records/3']], ['eeeeeeeeeeeeeeee', []]]) {
    // A tab on a newer view: its page and manifest are that view's.
    const app = await mount('/', { ...m26bViewing(), identity }, incidental, { bootstrap: { ...m26bPortal, identity } })
    const channel = app.channels.find((candidate) => candidate.name === 'backroom')
    channel.dispatchEvent(new app.dom.window.MessageEvent('message', { data: { apiBase: '/admin/api/v2', identity: '', ended: M26B_AS_SAM, return: '/admin/resources/users/records/3' } }))
    await sleep(20)
    assert.deepEqual(navigationsOf(app), expected, identity)
    assert.equal(reloadsOf(app), expected.length)
  }
  // A null way back follows the view's source page.
  const app = await mount('/', m26bViewing(), incidental, { bootstrap: m26bPortal, settle: 400 })
  const channel = app.channels.find((candidate) => candidate.name === 'backroom')
  channel.dispatchEvent(new app.dom.window.MessageEvent('message', { data: { apiBase: '/admin/api/v2', identity: '', ended: M26B_AS_SAM, return: null } }))
  await sleep(20)
  assert.deepEqual(navigationsOf(app), ['/admin'])
})

test('a 409 identity_changed with a way back opens it; one on another origin only reloads', async () => {
  for (const [back, expected] of [['/admin/resources/users/records/3', ['/admin/resources/users/records/3']], ['//evil.example', []]]) {
    const app = await mount('/resources/articles', { ...manifest({ fields: [field('id', { type: 'integer' })] }), identity: M26B_AS_SAM }, (method, path) =>
      isRows(path) ? { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'Reload.', return: back } } } : incidental(method, path),
    { bootstrap: { identity: M26B_AS_SAM } })
    assert.deepEqual(navigationsOf(app), expected, back)
    assert.equal(reloadsOf(app), 1)
  }
})

test('the manifest carries the identity; its 409 with a way back opens it', async () => {
  const sent = []
  const app = await mount('/', (headers) => {
    sent.push(headers['X-Backroom-Identity'])
    return { __reply: { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'Reload.', return: '/admin/resources/users/records/3' } } } }
  }, incidental, { bootstrap: m26bPortal, settle: 300 })
  assert.equal(sent[0], M26B_AS_SAM)
  assert.deepEqual(navigationsOf(app), ['/admin/resources/users/records/3'])
})

test('sign-out on a panel whose admins view others ends every view of the session first', async () => {
  const app = await mount('/', m18bSchema(), (method, path) =>
    path === '/logout' ? { body: {} } : method === 'DELETE' ? { body: { identity: M18B_ADMIN } } : incidental(method, path),
  { bootstrap: { identity: M18B_ADMIN, logoutUrl: '/logout' } })
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('Lena Lambert')))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  assert.deepEqual(app.writes().map((call) => [call.method, call.path, call.body]), [['DELETE', '/impersonation', { all: true }], ['POST', '/logout', undefined]])
})

test('a sign-out from the portal that fails after Stop goes back the way the view came', async () => {
  const app = await mount('/', m26bViewing(), (method, path) =>
    path === '/logout' ? { status: 500, body: {} } : method === 'DELETE' ? { body: { identity: '', return: '/admin/resources/users/records/3' } } : incidental(method, path),
  { bootstrap: { ...m26bPortal, logoutUrl: '/logout' } })
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('Sam Customer')))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  await sleep(50)
  assert.deepEqual(app.writes().map((call) => [call.method, call.path, call.body]), [['DELETE', '/impersonation', { all: true }], ['POST', '/logout', undefined]])
  assert.deepEqual(navigationsOf(app), ['/admin/resources/users/records/3'])
})

test("a 409 names the way back only for an ended view; a null way back follows the view's source page", async () => {
  // `error.return` there: the server matched this screen to the view that ended.
  for (const [error, expected] of [[{ return: null }, ['/admin']], [{}, []]]) {
    const app = await mount('/resources/articles', { ...manifest({ fields: [field('id', { type: 'integer' })] }), actor: m26bViewing().actor, identity: M26B_AS_SAM }, (method, path) =>
      isRows(path) ? { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'Reload.', ...error } } } : incidental(method, path),
    { bootstrap: m26bPortal })
    assert.deepEqual(navigationsOf(app), expected, JSON.stringify(error))
    assert.equal(reloadsOf(app), 1)
  }
})

test('a sign-out whose Stop answers a 409 with no way back never sends the next login to the source panel', async () => {
  const app = await mount('/', m26bViewing(), (method, path) =>
    path === '/logout' ? { status: 500, body: {} } : method === 'DELETE' ? { status: 409, body: { error: { code: 'identity_changed', key: 'error.identity_changed', params: {}, message: 'Reload.' } } } : incidental(method, path),
  { bootstrap: { ...m26bPortal, logoutUrl: '/logout' } })
  await app.click(app.$$('aside button').find((button) => button.textContent.includes('Sam Customer')))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sign out')))
  await sleep(50)
  assert.deepEqual(navigationsOf(app), [])
  assert.equal(reloadsOf(app), 1, 'it starts over where it is')
})

test('the audit names the panel a view was of, or the panel it came from', async () => {
  const names = { human: { 'user:2': 'Lena Lambert', 'user:5': 'Sam Customer' }, agent: {}, service: {} }
  const lifecycle = (id, event, after) => auditRow({ id, event, actor_id: 'user:2', actor_kind: 'human', surface: 'web', resource_slug: null, subject_id: null, subject_title: null, record_id: null, before: null, after: { target: 'user:5', impersonation: 'r1', ...after } })
  const rows = [
    lifecycle('c1', 'impersonation.started', { panel: 'portal', panel_name: 'Customer portal' }),
    lifecycle('c2', 'impersonation.stopped', { panel: 'portal', panel_name: 'Customer portal', minutes: 3 }),
    lifecycle('c3', 'impersonation.ended', { panel: 'portal', panel_name: 'Customer portal', minutes: 60, reason: 'ttl' }),
    lifecycle('f1', 'impersonation.started', { from_panel: 'main', from_panel_name: 'Backroom demo' }),
    lifecycle('f2', 'impersonation.stopped', { from_panel: 'main', from_panel_name: 'Backroom demo', minutes: 1 }),
    lifecycle('f3', 'impersonation.ended', { from_panel: 'main', from_panel_name: 'Backroom demo', minutes: 9, reason: 'login_changed' }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: rows.length, actors: names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /Lena Lambert started viewing Customer portal as Sam Customer/)
  assert.match(lines[1], /Lena Lambert stopped viewing Customer portal as Sam Customer after 3 minutes/)
  assert.match(lines[2], /Lena Lambert's view of Customer portal as Sam Customer ended: time ran out/)
  assert.match(lines[3], /Lena Lambert \(from Backroom demo\) started viewing as Sam Customer/)
  assert.match(lines[4], /Lena Lambert \(from Backroom demo\) stopped viewing as Sam Customer after 1 minute/)
  assert.match(lines[5], /Lena Lambert's view as Sam Customer \(from Backroom demo\) ended: the sign-in changed/)
})

// --- The consent page and app connections --------------------------------------------------------

const m25Query = '?response_type=code&client_id=brc_x&redirect_uri=http%3A%2F%2F127.0.0.1%3A9000%2Fcb&state=s'
const m25View = (over = {}) => ({
  client: { id: 'brc_x', name: 'Claude', kind: 'registered' }, redirect_host: 'localhost', loopback: true, resource_kind: 'mcp',
  requested_mode: 'read_only', max_mode: 'full', modes: ['read_only', 'standard', 'full'], max_ttl_seconds: 30 * 86_400,
  default_ttl_seconds: 30 * 86_400, active_count: 0, max_per_user: 3, brand: 'Test', cancel_redirect: 'http://127.0.0.1:9000/cb?error=access_denied', ...over,
})
const m25Schema = (actor = {}) => manifest({ fields: [], actor: { roles: ['editor'], is_admin: false, can_manage_tokens: false, personal_tokens: null, oauth: true, ...actor } })
const m25Consent = (view, decided) => (method, path) => {
  if (!path.startsWith('/oauth/authorize')) return incidental(method, path)
  return method === 'GET' ? view : decided
}

test('the consent page stands alone, preselects the requested mode and sends the choice with the query unchanged', async () => {
  const app = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent({ body: m25View() }, { body: { redirect: 'http://127.0.0.1:9000/cb?code=c&state=s' } }))
  assert.ok(app.$('nav') === null, 'no panel chrome')
  const text = app.$('main').textContent
  assert.match(text, /Claude wants to act for you in Test/)
  assert.match(text, /Unverified app/)
  assert.match(text, /An app on this computer/)
  assert.match(text, /Answers go to localhost/)
  assert.match(text, /tools \(MCP\)/)
  const [mode, expiry] = app.$$('select')
  assert.equal(mode.value, 'read_only')
  assert.deepEqual([...mode.options].map((option) => option.value), ['read_only', 'standard', 'full'])
  assert.deepEqual([...expiry.options].map((option) => Number(option.value) / 86_400), [1, 7, 30])
  assert.equal(expiry.value, String(30 * 86_400))
  await choose(app, mode, 'standard')
  await app.click(app.button('Allow'))
  const sent = app.calls.find((call) => call.method === 'POST')
  assert.equal(sent.path, `/oauth/authorize${m25Query}`)
  assert.deepEqual(sent.body, { decision: 'allow', access_mode: 'standard', ttl_seconds: 30 * 86_400, name: 'Claude' })
  assert.ok(app.$('[role=status][aria-label="Returning to the app…"]'), 'it follows the server redirect')
})

test('at the limit Allow is off and Deny still answers the app', async () => {
  const app = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent({ body: m25View({ active_count: 3 }) }, { body: { redirect: 'http://127.0.0.1:9000/cb?error=access_denied' } }))
  assert.match(app.$('main').textContent, /You already have 3 connected apps/)
  assert.ok(app.$('a[href="/admin/tokens"]'), 'a link to manage connections')
  assert.equal(app.button('Allow').disabled, true)
  await app.click(app.button('Deny'))
  assert.deepEqual(app.calls.find((call) => call.method === 'POST').body, { decision: 'deny' })
})

test('an unknown app is an error with nowhere to go; a refusal offers Cancel', async () => {
  const unknown = { status: 400, body: { error: { code: 'oauth_invalid_client', message: 'This app is not known here.', trace_id: 't-400' } } }
  const invalid = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent(unknown, unknown))
  assert.match(invalid.$('main').textContent, /This request can.t be used/)
  assert.match(invalid.$('main').textContent, /This app is not known here/)
  assert.equal(invalid.button('Cancel'), undefined)
  assert.equal(invalid.button('Allow'), undefined)

  const forbidden = {
    status: 403,
    body: { error: { code: 'forbidden', message: 'Not while viewing as someone else.', key: 'impersonation.not_allowed', params: {} }, cancel_redirect: 'http://127.0.0.1:9000/cb?error=access_denied' },
  }
  const refused = await mount(`/authorize${m25Query}`, m25Schema({ oauth: false }), m25Consent(forbidden, forbidden))
  assert.match(refused.$('main').textContent, /You can.t connect this app/)
  assert.ok(refused.button('Cancel'), 'Cancel goes back to the app')
  assert.equal(refused.button('Allow'), undefined)
})

test('laravel-rust 0.3: a decision\'s CSRF token mismatch is no refusal: it asks for a reload and keeps the choice', async () => {
  const app = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent({ body: m25View() }, csrfMismatch))
  await app.click(app.button('Allow'))
  await sleep(50)
  const text = app.$('main').textContent
  assert.doesNotMatch(text, /You can.t connect this app/)
  assert.match(text, /This page has expired\. Reload it and try again\./)
  assert.ok(app.button('Allow'), 'the request is still shown')
  assert.equal(app.button('Allow').disabled, false, 'and can be sent again')
})

test('someone who only connects apps finds Tokens, sees the app, and mints nothing', async () => {
  const row = tokenRecord({
    name: 'Claude at work', actor_id: 'agent:user:1/oauth.cli', read_only: true, access_mode: 'standard',
    on_behalf_of: 'user:1', created_at: new Date().toISOString(), oauth_client_id: 'brc_x', oauth_client_name: 'Claude', oauth_resource: 'mcp',
  })
  const app = await mount('/tokens', m25Schema({ oauth: false, has_oauth_tokens: true }), () => ({ body: { data: [row], actors: { human: { 'user:1': 'Ada' }, agent: {}, service: {} } } }))
  assert.ok(app.$('a[href="/admin/tokens"]'), 'the nav links the page')
  assert.equal(app.button('New token'), undefined, 'no mint button')
  assert.match(app.$('main tbody tr').textContent, /Connected through Claude · tools \(MCP\)/)
  assert.match(app.$('main').textContent, /Apps you connected act for you/)
})

test('the built-in CLI client names no product: a neutral heading and connection name in the viewer\'s language', async () => {
  const cli = { id: 'backroom-cli', name: 'Command-line application', kind: 'cli' }
  const view = (name) => ({ body: m25View({ client: { ...cli, name }, brand: 'Acme', resource_kind: 'api' }) })
  const done = { body: { redirect: 'http://127.0.0.1:9000/cb?code=c&state=s' } }
  const app = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent(view(cli.name), done))
  const text = app.$('main').textContent
  assert.match(text, /A command-line application wants to act for you in Acme/)
  assert.match(text, /An app on this computer/)
  assert.doesNotMatch(text, /backroom/i)
  assert.equal(app.$('#oauth-name').value, 'Command-line application')
  await app.click(app.button('Allow'))
  assert.equal(app.calls.find((call) => call.method === 'POST').body.name, 'Command-line application')

  // The demo's Russian catalog, as the panel serves it.
  const ru = JSON.parse(readFileSync(testUrl('fixtures/catalog.ru.json'), 'utf8'))
  const translated = await mount(`/authorize${m25Query}`, m25Schema(), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: ru }
    return m25Consent(view('Консольное приложение'), done)(method, path)
  }, { bootstrap: ruBootstrap })
  const russian = translated.$('main').textContent
  assert.match(russian, /Консольное приложение хочет действовать от вашего имени в Acme/)
  assert.doesNotMatch(russian, /backroom/i)
  assert.equal(translated.$('#oauth-name').value, 'Консольное приложение')

  // A connection keeps the name the person typed; the Tokens page names the client neutrally.
  const row = tokenRecord({
    name: 'Ada\'s laptop', actor_id: 'agent:user:1/oauth.cli', read_only: false, access_mode: 'standard',
    on_behalf_of: 'user:1', created_at: new Date().toISOString(), oauth_client_id: 'backroom-cli', oauth_client_name: 'Command-line application', oauth_resource: 'api',
  })
  const tokens = await mount('/tokens', m25Schema({ oauth: false, has_oauth_tokens: true }), () => ({ body: { data: [row], actors: { human: { 'user:1': 'Ada' }, agent: {}, service: {} } } }))
  const line = tokens.$('main tbody tr').textContent
  assert.match(line, /Ada's laptop/)
  assert.match(line, /Connected through Command-line application · API/)
  assert.doesNotMatch(line, /backroom/i)
})

test('a long translation of the CLI client\'s name is cut to the 100 characters a connection name may have', async () => {
  const cli = { id: 'backroom-cli', name: 'Command-line application', kind: 'cli' }
  const done = { body: { redirect: 'http://127.0.0.1:9000/cb?code=c&state=s' } }
  // Characters outside the Basic Multilingual Plane count once, as the server counts them.
  const long = '🛠'.repeat(5) + 'Консольное приложение для работы с панелью '.repeat(4)
  const ru = JSON.parse(readFileSync(testUrl('fixtures/catalog.ru.json'), 'utf8'))
  const catalog = { ...ru, strings: { ...ru.strings, 'oauth.cli': long } }
  const app = await mount(`/authorize${m25Query}`, m25Schema(), (method, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return m25Consent({ body: m25View({ client: cli, brand: 'Acme', resource_kind: 'api' }) }, done)(method, path)
  }, { bootstrap: ruBootstrap })
  const expected = Array.from(long).slice(0, 100).join('')
  assert.equal(Array.from(long).length > 100, true)
  assert.equal(app.$('#oauth-name').value, expected)
  await app.click(app.button('Разрешить'))
  const sent = app.calls.find((call) => call.method === 'POST').body.name
  assert.equal(sent, expected.trim())
  assert.equal(Array.from(sent).length <= 100, true)
})

test('with OAuth off, /authorize is the panel not-found page; a 422 shows its field message', async () => {
  const off = { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
  const app = await mount(`/authorize${m25Query}`, m25Schema({ oauth: false }), m25Consent(off, off))
  assert.ok(app.$('nav'), 'the panel chrome')
  assert.doesNotMatch(app.$('main').textContent, /This request can.t be used/)

  const invalid = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { name: ['A name of 1–100 characters is required.'] } } } }
  const form = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent({ body: m25View() }, invalid))
  await form.click(form.button('Allow'))
  assert.match(form.$('main').textContent, /A name of 1–100 characters is required/)
  assert.ok(form.$('#oauth-mode[aria-describedby="oauth-mode-help"]'), 'the help text describes the select')
})

test('a maximum expiry that is not whole days or hours shows exactly', async () => {
  for (const [max, label] of [[36 * 3600, 'The maximum (36 hours)'], [90 * 60, 'The maximum (90 minutes)']]) {
    const app = await mount(`/authorize${m25Query}`, m25Schema(), m25Consent({ body: m25View({ max_ttl_seconds: max, default_ttl_seconds: max }) }, { body: {} }))
    const [, expiry] = app.$$('select')
    assert.equal(expiry.selectedOptions[0].textContent, label)
  }
})

test('after a sign-out or identity change a read sends no tag from before', async () => {
  let reads = 0
  const app = await mount('/pages/ops', m27Page([m27Slot('report', 'table', { cache_secs: 60 })]), (method, path) => {
    if (!path.startsWith('/pages/ops/items/report')) return incidental(method, path)
    reads += 1
    return { body: m27Item('report', m27Table()), headers: { etag: `W/"t${reads}"` } }
  })
  app.dom.window.__backroomCache.forgetAll()
  await app.click(app.$('[data-slot=report] button[data-refresh]'))
  await sleep(100)
  const sent = app.headers.filter((entry) => entry.path.startsWith('/pages/ops/items/report'))
  assert.ok(sent.length >= 2)
  assert.equal(sent.at(-1).headers['If-None-Match'], undefined, 'a new generation never sends an older tag')
})

test('shell schema prefetch: adopts matching 200 and 304, ignores stale or invalidated, revalidates expired impersonation, and falls back on transport rejection', async () => {
  const sample = manifest({ fields: [field('id', { type: 'integer' }), field('title', { type: 'string' }, { show_in_list: true })], actor: { display_name: 'Ada' } })
  const emptyApi = () => ({ body: { data: {} } })
  const schemaCalls = (app) => app.calls.filter((c) => c.method === 'GET' && c.path === '/schema').length

  // 1. Matching cold 200 prefetch: adopted once, zero extra /schema fetches, handle deleted and closed.
  let closed = 0
  const cold = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      win.__backroomSchemaPrefetch = {
        etag: null,
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: false,
        promise: Promise.resolve(new Response(JSON.stringify(sample), { status: 200, headers: { 'content-type': 'application/json', etag: '"v1"' } })),
        close: () => { closed++ },
      }
    },
  })
  assert.equal(schemaCalls(cold), 0, `matching cold prefetch avoids duplicate /schema fetch: ${JSON.stringify(cold.calls)}`)
  assert.equal(closed, 1, 'prefetch channel closes on adoption')
  assert.equal(cold.dom.window.__backroomSchemaPrefetch, undefined, 'handle is deleted after adoption')
  assert.match(cold.$('body').textContent, /Articles/)

  // 2. Matching warm 304 prefetch with cached sessionStorage manifest.
  const warm = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      win.sessionStorage.setItem('backroom:main:schema', JSON.stringify({ etag: '"v1"', manifest: sample }))
      win.__backroomSchemaPrefetch = {
        etag: '"v1"',
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: false,
        promise: Promise.resolve(new Response(null, { status: 304, headers: { etag: '"v1"' } })),
      }
    },
  })
  assert.equal(schemaCalls(warm), 0, 'matching 304 prefetch reuses cached manifest without duplicate fetch')
  assert.match(warm.$('body').textContent, /Articles/)

  // 3. Mismatched etag: ignored and falls back to live /schema fetch.
  const stale = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      win.sessionStorage.setItem('backroom:main:schema', JSON.stringify({ etag: '"v2"', manifest: sample }))
      win.__backroomSchemaPrefetch = {
        etag: '"v1"',
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: false,
        promise: Promise.resolve(new Response(null, { status: 304, headers: { etag: '"v1"' } })),
      }
    },
  })
  assert.equal(schemaCalls(stale), 1, 'mismatched etag triggers a live /schema fetch')

  // 4. Invalidated prefetch (e.g. identity changed before app boot): ignored and fetches live.
  const inv = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      win.__backroomSchemaPrefetch = {
        etag: null,
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: true,
        promise: Promise.resolve(new Response(JSON.stringify(sample), { status: 200, headers: { 'content-type': 'application/json' } })),
      }
    },
  })
  assert.equal(schemaCalls(inv), 1, 'invalidated prefetch is never adopted')

  // 5. Prefetched impersonation already expired before adoption: revalidates live.
  const expiredSample = manifest({
    fields: [field('id', { type: 'integer' })],
    actor: { impersonation: { read_only: true, expires_at: '2020-01-01T00:00:00Z' } },
  })
  const expired = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      win.__backroomSchemaPrefetch = {
        etag: null,
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: false,
        promise: Promise.resolve(new Response(JSON.stringify(expiredSample), { status: 200, headers: { 'content-type': 'application/json' } })),
      }
    },
  })
  assert.equal(schemaCalls(expired), 1, 'expired impersonation prefetch revalidates live')

  // 6. Rejected prefetch transport promise: falls back once to live /schema fetch and recovers.
  const recovered = await mount('/', sample, emptyApi, {
    settle: 250,
    before: (win) => {
      const rejected = Promise.reject(new TypeError('offline'))
      rejected.catch(() => {})
      win.__backroomSchemaPrefetch = {
        etag: null,
        apiBase: '/admin/api/v2',
        identity: null,
        invalidated: false,
        promise: rejected,
      }
    },
  })
  assert.equal(schemaCalls(recovered), 1, 'transport rejection falls back to a live /schema fetch')
  assert.match(recovered.$('body').textContent, /Articles/)
})

test('the brand opens a panel switcher with two or more panels, and stays plain with one', async () => {
  const one = await mount('/', m10Manifest(), incidental, { bootstrap: { panels: [m30Panels[1]] } })
  assert.ok(one.$('[data-panel-switcher]') === null, 'one panel: no switcher')
  const none = await mount('/', m10Manifest(), incidental)
  assert.ok(none.$('[data-panel-switcher]') === null, 'no list: no switcher')

  const app = await mount('/', m10Manifest(), incidental, { bootstrap: { panels: m30Panels } })
  const trigger = app.$('[data-panel-switcher]')
  assert.ok(trigger, 'a switcher')
  assert.match(trigger.textContent, /Test/)
  await app.click(trigger)
  const menu = app.$('[role=menu]')
  assert.equal(menu?.getAttribute('aria-label'), 'Switch panel')
  const entries = [...menu.querySelectorAll('[role=menuitem]')]
  assert.deepEqual(entries.map((entry) => entry.textContent.trim()), ['Help desk', 'Test Ops'], 'in the server\'s order')
  assert.equal(entries[0].tagName, 'A', 'another panel is a plain link')
  assert.equal(entries[0].getAttribute('href'), '/desk')
  assert.equal(entries[0].getAttribute('target'), null, 'in this tab')
  assert.equal(entries[1].tagName, 'BUTTON', 'the current panel is not a link')
  assert.ok(entries[1].querySelector('[aria-label="Current panel"]'), 'and carries the current mark')
  const before = app.dom.window.location.pathname
  await app.click(entries[1])
  assert.equal(app.dom.window.location.pathname, before, 'choosing the current panel stays put')
})

test('in the drawer, the brand row leaves room for the close button; the switcher is labelled', async () => {
  const app = await mount('/', m10Manifest(), incidental, { bootstrap: { panels: m30Panels } })
  await app.click(app.$('button[aria-label="Open menu"]'))
  const drawer = app.$('button[aria-label="Close menu"]').closest('aside')
  const row = drawer.querySelector('[data-brand-row]')
  assert.ok(row?.contains(drawer.querySelector('[data-panel-switcher]')), 'the switcher is in the row')
  assert.ok(row.className.split(' ').includes('pr-11'), row.className)
  assert.ok(row.className.split(' ').includes('lg:pr-4'), 'and only below lg')
  const trigger = drawer.querySelector('[data-panel-switcher]')
  assert.equal(trigger.getAttribute('title'), 'Switch panel')
  const monogram = trigger.querySelector('.bg-brand')
  assert.equal(monogram?.getAttribute('aria-hidden'), 'true', 'the initial is decoration')
})

test('the top bar keeps breadcrumbs, the switcher, the controls and the account in their places', async () => {
  const schema = m31Manifest({ has_banner: true })
  schema.tenancy = { bound: true, tenant: '7' }
  schema.actor = { ...schema.actor, display_name: 'Mia Moreau', roles: ['support_lead'] }
  // A trail of one crumb only repeats the page's heading, so the top bar shows it from two crumbs on.
  const single = await mount('/resources/orders', schema, m31Api((_, path) => (path === '/banner' ? { body: { banner: m30Banner() } } : null)), { bootstrap: { panels: m30Panels } })
  assert.ok(single.$('nav[aria-label="Breadcrumb"]') === null, 'no trail of one crumb')
  const app = await mount('/resources/orders/new', schema, m31Api((_, path) => (path === '/banner' ? { body: { banner: m30Banner() } } : null)), { bootstrap: { panels: m30Panels } })
  // The trail is in <main>, after the banner, before the page.
  assert.ok(app.$('header nav[aria-label="Breadcrumb"]') === null, 'none in the header')
  const main = app.$('main')
  const crumbs = main.querySelector('nav[aria-label="Breadcrumb"]')
  assert.ok(crumbs?.className.split(' ').includes('mb-4'), crumbs?.className)
  assert.ok(main.querySelector('[data-banner]').compareDocumentPosition(crumbs) & 4, 'after the banner')
  assert.ok(crumbs.compareDocumentPosition(main.querySelector('h1')) & 4, 'before the page')
  assert.match(crumbs.textContent, /Orders/)
  // The switcher is in the left cluster.
  const left = app.$('header [data-top-left]')
  assert.ok(left.querySelector('[data-panel-switcher]'), 'the switcher')
  assert.ok(!left.querySelector('[data-panel-switcher]').className.split(' ').includes('w-full'), 'as wide as its content')
  assert.ok(!left.querySelector('[data-panel-switcher]').className.split(' ').includes('-mx-1.5'), 'no negative margin taking its width off the name')
  // Small screens get the drawer; the bar's nav and account menu are lg and up.
  assert.ok(m31Bar(app).className.split(' ').includes('hidden') && m31Bar(app).className.split(' ').includes('lg:flex'))
  const drawerButton = left.querySelector('button[aria-label="Open menu"]')
  assert.ok(drawerButton.className.split(' ').includes('lg:hidden'))
  // Named by its hidden text (the avatar's initials are decoration), so the name matches what it says.
  const account = app.$$('header button').find((candidate) => candidate.querySelector(':scope > .sr-only')?.textContent === 'Mia Moreau')
  assert.ok(account.closest('.hidden.lg\\:block'), 'the header account menu is lg and up')
  // The account trigger and the menu's header row say who, with which roles, in which tenant.
  assert.equal(account.getAttribute('title'), 'Mia Moreau\nSupport lead\nTenant 7')
  await app.click(account)
  // The header sits beside the menu (which holds only items) and describes it.
  const accountMenu = app.$('[role=menu]')
  const header = app.dom.window.document.getElementById(accountMenu.getAttribute('aria-describedby'))
  assert.ok(header && !accountMenu.contains(header), 'a header outside the menu')
  assert.match(header.textContent, /Mia Moreau.*Support lead.*Tenant 7/)
  const roles = [...accountMenu.children].map((child) => child.getAttribute('role'))
  assert.ok(roles.length > 0 && roles.every((role) => role === 'menuitem' || role === 'separator'), roles.join('|'))
  assert.ok(header.querySelector('button, a, [tabindex]') === null, 'nothing to focus in it')
  // A click in the header is inside the menu: it stays open.
  header.dispatchEvent(new app.dom.window.MouseEvent('mousedown', { bubbles: true }))
  await sleep(30)
  assert.ok(app.$('[role=menu]') === accountMenu, 'a click in the header keeps the menu open')
  assert.ok(app.dom.window.document.activeElement.getAttribute('role') === 'menuitem', 'focus starts on the first item, past the header')
  assert.deepEqual(app.$$('[role=menu] [role=menuitem]').map((item) => item.textContent).slice(0, 3), ['Light theme', 'Dark theme', 'System theme'])
  m31Key(app, app.dom.window.document.activeElement, 'Escape')
  await sleep(30)
  // The drawer holds the full sidebar, account menu included.
  await app.click(drawerButton)
  const drawer = app.$('button[aria-label="Close menu"]').closest('aside')
  assert.ok(drawer.querySelector('nav a[href$="/resources/orders"]'), 'the nav')
  assert.ok([...drawer.querySelectorAll('button[aria-haspopup=menu]')].some((button) => button.textContent.includes('Mia Moreau')), 'the account menu')
  // The header's controls are all there.
  assert.ok(app.$('header button[data-backroom-target="search"]'), 'Search')
  assert.ok(app.$('header button[aria-label="Toggle theme"]'), 'Toggle theme')
})

test('host.api aborts on sign-out and identity reset, but not on a deny elsewhere', async () => {
  const app = await mount('/pages/ops', m32PageSchema({ tabs: undefined }), (method, path) => {
    if (path.startsWith('/slow')) return { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ }
    if (path.startsWith('/denied')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    return m32PageApi()(method, path)
  }, { bootstrap: m32Boot(['ext-page']), before: (window) => m32Define(window, 'ext-page', M32_PAGE_PROPS) })
  await m32Until(() => app.$('ext-page'))
  const el = app.$('ext-page')
  const host = el.values.host
  const signal = (path) => app.signals.find((call) => call.path === path)?.signal
  void host.api('/slow/1').catch(() => {})
  await sleep(20)
  // A routine deny elsewhere (a current read's 403) bumps the generation and refetches, never aborts.
  await app.dom.window.__backroomCache.load(['denied'], '/denied').catch(() => {})
  await sleep(50)
  assert.ok(el.isConnected, 'the page element stays mounted')
  assert.equal(signal('/slow/1').aborted, false, 'a deny elsewhere')
  app.dom.window.__backroomCache.setRevision('"other"')
  await sleep(20)
  assert.equal(signal('/slow/1').aborted, true, 'an identity reset')
  void host.api('/slow/2').catch(() => {})
  await sleep(20)
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:signed-out'))
  await sleep(20)
  assert.equal(signal('/slow/2').aborted, true, 'a sign-out')
})

test('a host call from a first-commit connectedCallback sees the manifest; after a sign-out none is kept', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { element: 'ext-early' })]
  const schema = manifest({ fields })
  schema.resources[0].actions = [actionEntry({ name: 'publish', label: 'Publish', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['index'], approval: null })]
  const app = await mount('/resources/articles/new', schema, (method, path) => (path === '/out' ? { status: 401, body: { error: { code: 'unauthenticated', message: 'Out.' } } } : incidental(method, path)), {
    bootstrap: m32Boot(['ext-early']),
    before: (window) => m32Define(window, 'ext-early', M32_FIELD_PROPS, { connect(el) { el.early ??= m32Watch(el.host.runAction({ resource: 'articles', action: 'publish', ids: [1] })) } }),
  })
  const el = app.$('ext-early')
  await m32Until(() => m32Dialog(app))
  assert.equal(el.early.state, 'pending', 'the action opened at connect')
  assert.match(m32Dialog(app).textContent, /Publish/)
  await app.click(m32DialogButton(app, 'Cancel'))
  await m32Until(() => el.early.state !== 'pending')
  const host = el.values.host
  await host.api('/out')
  await sleep(50)
  assert.match(app.$('#root').textContent, /session/i, 'signed out')
  assert.equal(await m32RefusalSoon(host.runAction({ resource: 'articles', action: 'publish' })), 'HostError:unavailable', 'no manifest kept')
})

test('a sign-out unmounts the shell element and aborts its request', async () => {
  const app = await m33ShellApp('/', { api: (method, path) => (path.startsWith('/slow') ? { body: { data: {} }, delay: 5000, __unchecked: true /* an extension's own path, not a backroom route */ } : null) })
  const el = app.$('ext-tour')
  void el.values.host.api('/slow/1').catch(() => {})
  await sleep(20)
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:signed-out'))
  await sleep(50)
  assert.ok(!el.isConnected && app.$('[data-backroom-shell]') === null)
  assert.equal(app.signals.find((call) => call.path === '/slow/1').signal.aborted, true)
})

test('no shell element on /authorize, the loading spinner or the error card', async () => {
  const tags = ['ext-tour']
  const consent = await mount(`/authorize${m25Query}`, m33WithShell(m25Schema(), tags), m25Consent({ body: m25View() }, { body: {} }), { bootstrap: m32Boot(tags), before: (window) => m32Define(window, 'ext-tour', M33_SHELL_PROPS) })
  assert.ok(consent.$('main'))
  assert.ok(consent.$('ext-tour') === null)
  const loading = await mount('/', { __reply: { status: 200, body: m33WithShell(m33Manifest(), tags), delay: 1000 } }, m33Api(), { bootstrap: m32Boot(tags), before: (window) => m32Define(window, 'ext-tour', M33_SHELL_PROPS), settle: 0 })
  await sleep(50)
  assert.ok(loading.$('ext-tour') === null, 'while the manifest loads')
  // The reply lands before the test returns (a later one would mount into the next test's
  // document); the element mounts once the shell is there.
  await m32Until(() => loading.$('ext-tour'), 3000)
  assert.ok(loading.$('ext-tour'), 'mounted once the manifest is in')
  const failed = await mount('/', { __reply: { status: 500, body: { error: { code: 'internal', message: 'Down.' } } } }, m33Api(), { bootstrap: m32Boot(tags), before: (window) => m32Define(window, 'ext-tour', M33_SHELL_PROPS) })
  assert.match(failed.dom.window.document.body.textContent, /Down|wrong|error/i)
  assert.ok(failed.$('ext-tour') === null)
})
