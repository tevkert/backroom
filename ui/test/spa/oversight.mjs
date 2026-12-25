// SPA tests: approvals, runs, the inbox, notifications, the audit log, tokens and governance.
import assert from 'node:assert/strict'
import { after } from 'node:test'
import { readFileSync } from 'node:fs'
import { NO_ACTORS, RECORD_ACTIONS, approvalView, requestsReply, auditPage, countOf, governance, inbox, incidental, isCount, mount, named, open, page, record, runView, runsPage, shellRead, sleep, test, testUrl } from './harness.mjs'
import { AWAITING, M18B_ADMIN, RUNS_ACTIVE, actionEntry, auditRow, auditRows, awaiting, cacheApi, choose, completed, csrfMismatch, dashboardItem, deleteFirstRow, deny, dialogButton, dialogForm, dryRun, dryTargets, field, go, group, headerAction, heading, isRows, keysSchema, lists, m10Manifest, m11Approval, m11Names, m11Schema, m16Record, m16WriteManifest, m17Choose, m17FileSchema, m17Image, m17PageSchema, m27Item, m27Note, m27Page, m27PageAction, m27Slot, m28bInline, m29ApprovalSchema, m29Choose, m29Import, m29OpenImport, m29UploadCalls, m29Uploads, m31Api, m31Bar, m31Key, m31Manifest, m31Trigger, m9Manifest, mainReady, manifest, manyHints, markdownFields, metricItem, notFound, notice, offering, params, pendingApproval, recordReply, rejected, rows3, ruBootstrap, ruCatalog, tagChips, tile, toastTexts, tokenRecord, trashedReply, valueCard, waitFor, widgetItem, widgetSlot, withAction, withDashboard, withTrash, written } from './fixtures.mjs'

test('rejecting asks for confirmation and a reason; cancelling does nothing', async () => {
  const approval = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
    diff_preview: null, approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent',
    approved_by_id: null, decision_reason: null, result: null, expires_at: '2030-01-01T00:00:00Z', decided_at: null, created_at: '2026-01-01T00:00:00Z',
  })
  const app = await mount('/approvals', manifest({ fields: [] }), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : method === 'POST' ? { body: { data: { ...approval, status: 'rejected' }, actors: NO_ACTORS } } : { body: named(path === '/approvals/a1' ? approval : [approval]) })
  await app.click(app.button('Reject'))
  const dialog = () => app.$('[role=dialog]')
  const dialogButton = (text) => [...dialog().querySelectorAll('button')].find((button) => button.textContent.trim() === text)
  assert.ok(dialog(), 'a confirmation dialog opens')
  await app.click(dialogButton('Cancel'))
  assert.equal(dialog(), null)
  assert.deepEqual(app.writes(), [])

  await app.click(app.button('Reject'))
  await app.type(dialog().querySelector('textarea'), 'Not yet.')
  await app.click(dialogButton('Reject'))
  assert.deepEqual(app.writes(), [{ method: 'POST', path: '/approvals/a1/reject', body: { reason: 'Not yet.' } }])
})

test('a self-request follows the server\'s decision: decidable when allowed, worded by its code when not', async () => {
  const approval = approvalView({ requested_by_id: 'user:1', requested_by_kind: 'human', expires_at: '2030-01-01T00:00:00Z' })
  const allowed = await mount('/approvals', manifest({ fields: [], panel: { allow_self_approval: true } }), (_, path) => requestsReply(path, [approval]))
  assert.ok(allowed.button('Approve and run'))
  const own = { ...approval, decision: { can_decide: false, reason: 'Server wording.', reason_code: 'self' } }
  const refused = await mount('/approvals', manifest({ fields: [] }), (_, path) => requestsReply(path, [own]))
  assert.ok(refused.button('Approve and run') === undefined)
  assert.match(refused.$('main').textContent, /another approver must decide/)
})
const approvalWith = (id, status) => approvalView({ id, status, expires_at: '2030-01-01T00:00:00Z' })

test('a decision that finishes after switching to History stays in History', async () => {
  const app = await mount('/approvals', manifest({ fields: [] }), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') return { body: { data: approvalWith('a1', 'executed'), actors: NO_ACTORS }, delay: 600 }
    if (path === '/approvals/a1') return { body: { data: approvalWith('a1', 'executed'), actors: NO_ACTORS } }
    return { body: { data: [path.includes('view=history') ? approvalWith('r1', 'rejected') : approvalWith('a1', 'pending')], actors: NO_ACTORS } }
  })
  app.button('Approve and run').click()
  await sleep(50)
  app.$$('[role=tab]').find((tab) => tab.textContent === 'History').click()
  await sleep(900)
  assert.equal(app.dom.window.location.search, '?view=history')
  assert.match(app.$('[aria-label=Requests]').textContent, /Rejected/)
})

test('the approvals badge asks for a count once, not on every navigation', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true })] })
  const app = await mount('/', schema, (method, path) => {
    if (path === '/inbox') return { body: inbox({ approvals_waiting: 2 }) }
    if (isCount(path)) return countOf(0)
    if (path.startsWith('/resources/')) return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  for (const label of ['Articles', 'Approvals', 'Dashboard']) {
    app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith(label)).click()
    await sleep(80)
  }
  assert.equal(app.calls.filter((call) => call.path === '/inbox').length, 1)
  assert.equal(app.calls.filter((call) => call.path === '/approvals/waiting').length, 0, 'the inbox replaced it')
  assert.equal(app.calls.filter((call) => call.path.startsWith('/approvals?status=pending&per_page')).length, 0)
  assert.ok(app.$$('nav a').find((anchor) => anchor.textContent.includes('Approvals')).textContent.includes('2'))
})

test('typing in a dialog keeps focus in the field being typed into', async () => {
  const app = await mount('/tokens', manifest({ fields: [] }), incidental)
  await app.click(app.button('New token'))
  const actor = app.$('input[placeholder="agent:release-bot"]')
  actor.focus()
  await app.type(actor, 'agent:r')
  assert.ok(app.dom.window.document.activeElement === actor)
})

test('the approval preview shows complete values', async () => {
  const long = 'x'.repeat(90)
  const approval = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
    diff_preview: { targets: [{ id: 1, meta: { summary: long, visibility: 'public' }, body: `${long} THE END` }] },
    approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent',
    approved_by_id: null, decision_reason: null, result: null, expires_at: '2030-01-01T00:00:00Z', decided_at: null, created_at: '2026-01-01T00:00:00Z',
  })
  const schema = manifest({ fields: [field('id', { type: 'integer' }), field('meta', { type: 'object' }, { raw_json: true }), field('body', { type: 'string' }, { kind: 'text' })] })
  const app = await mount('/approvals', schema, (_, path) => requestsReply(path, [approval]))
  const text = app.$('main').textContent
  assert.ok(text.includes('visibility') && text.includes('THE END'), text)
})

test('an import commit\'s request shows its file, mode, match column, columns and counts', async () => {
  const approval = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: '@import', side_effect: 'mutating', target_ids: [], target_count: 0, input: { check: 'c1' },
    diff_preview: { import: {
      check: 'c1', mode: 'upsert', format: 'csv', match_on: 'title', file: { name: 'orders.csv', size: 2048, sha256: 'ab'.repeat(32) },
      columns: ['title', 'body'], rows: 600, would_write: 540, write_bound: 590, invalid: 10,
    } },
  })
  const schema = manifest({ fields: [field('id', { type: 'integer' }), field('title', { type: 'string', title: 'Headline' }), field('body', { type: 'string', title: 'Text' }, { kind: 'text' })] })
  const app = await mount('/approvals', schema, (_, path) => requestsReply(path, [approval]))
  const plan = app.$('[data-import-plan]')
  assert.ok(plan, app.$('main').textContent)
  const pairs = [...plan.querySelectorAll('dt')].map((dt) => [dt.textContent, dt.nextElementSibling.textContent])
  assert.deepEqual(pairs, [
    ['File', 'orders.csv (2.0 KB)'],
    ['Mode', 'Create or update'],
    ['Matched on', 'Headline'],
    ['Columns', 'HeadlineText'],
    ['Rows in the file', '600'],
    ['Rows the check would write', '540'],
    ['Most rows it may write', '590'],
    ['Rows with errors', '10'],
  ])
  assert.deepEqual([...plan.querySelectorAll('[data-chip]')].map((chip) => chip.textContent), ['Headline', 'Text'])
})

test('a denied reload removes previously shown data', async () => {
  let denied = false
  const row = { id: 'e1', trace_id: 't', surface: 'web', actor_id: 'cached.private', actor_kind: 'human', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'ok', before: null, after: null, created_at: '2026-01-01T00:00:00Z', requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null }
  const app = await mount('/audit', manifest({ fields: [] }), (method, path) => {
    if (path.startsWith('/audit')) return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : { body: auditPage([row]) }
    return incidental(method, path)
  })
  assert.ok(app.$('main').textContent.includes('cached.private'))
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Dashboard')).click()
  await sleep(100)
  denied = true
  app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith('Audit')).click()
  await sleep(200)
  assert.ok(!app.$('main').textContent.includes('cached.private'), app.$('main').textContent)
})

test('Tab stays inside an open dialog', async () => {
  const app = await mount('/tokens', manifest({ fields: [] }), incidental)
  await app.click(app.button('New token'))
  const dialog = app.$('[role=dialog]')
  const focusable = [...dialog.querySelectorAll('button, input, select, textarea')]
  focusable.at(-1).focus()
  const tab = new app.dom.window.KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
  app.dom.window.document.activeElement.dispatchEvent(tab)
  assert.equal(tab.defaultPrevented, true, 'Tab from the last control wraps instead of leaving')
  assert.ok(dialog.contains(app.dom.window.document.activeElement))
  assert.ok(app.$('#root').inert || app.$('#root').hasAttribute('inert'), 'the page behind is inert')
})

test('a request expiring months from now does not spin the expiry timer', async () => {
  const warnings = []
  const onWarning = (warning) => warnings.push(warning.name)
  process.on('warning', onWarning)
  const later = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
    diff_preview: null, approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent',
    approved_by_id: null, decision_reason: null, result: null, expires_at: '2030-01-01T00:00:00Z', decided_at: null, created_at: '2026-01-01T00:00:00Z',
  })
  await mount('/approvals', manifest({ fields: [] }), (_, path) => requestsReply(path, [later]))
  await sleep(100)
  process.off('warning', onWarning)
  assert.ok(!warnings.includes('TimeoutOverflowWarning'), warnings.join(','))
})

test('an overdue request is shown as expired, not decidable', async () => {
  const overdue = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
    diff_preview: null, approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent',
    approved_by_id: null, decision_reason: null, result: null, expires_at: '2020-01-01T00:00:00Z', decided_at: null, created_at: '2019-12-31T00:00:00Z',
  })
  const app = await mount('/approvals', manifest({ fields: [] }), (_, path) => requestsReply(path, [overdue]))
  assert.equal(app.button('Approve and run'), undefined)
  assert.ok(app.$$('main span').some((span) => span.textContent === 'Expired'))
})

test('a request that expires while the inbox is open stops being decidable', async () => {
  const soon = approvalView({
    id: 'a1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
    diff_preview: null, approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent',
    approved_by_id: null, decision_reason: null, result: null, expires_at: new Date(Date.now() + 600).toISOString(), decided_at: null, created_at: '2026-01-01T00:00:00Z',
  })
  const app = await mount('/approvals', manifest({ fields: [] }), (_, path) => requestsReply(path, [soon]))
  assert.ok(app.button('Approve and run'), 'decidable before the deadline')
  await sleep(1000)
  assert.equal(app.button('Approve and run'), undefined, 'not decidable after it')
})

test('Shift+Tab from a dialog with no fields stays inside it', async () => {
  const row = { id: 'e1', trace_id: 't', surface: 'web', actor_id: 'user:1', actor_kind: 'human', token_id: null, requested_by_id: null, approved_by_id: null, event: 'resource.updated', resource_slug: 'articles', record_id: '1', action_name: null, outcome: 'ok', before: null, after: null, created_at: '2026-01-01T00:00:00Z', requested_by_kind: null, impersonator_id: null, on_behalf_of: null, access_mode: null, subject_id: null, subject_title: null }
  const app = await mount('/audit', manifest({ fields: [] }), (method, path) => (path.startsWith('/audit') ? { body: auditPage([row]) } : incidental(method, path)))
  await app.click(app.$('button[aria-label="Details"]'))
  const dialog = app.$('[role=dialog]')
  assert.ok(app.dom.window.document.activeElement === dialog)
  const back = new app.dom.window.KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true })
  dialog.dispatchEvent(back)
  assert.equal(back.defaultPrevented, true)
  assert.ok(dialog.contains(app.dom.window.document.activeElement))
})

test('an old ?id= link opens the request, even beyond the list', async () => {
  const others = Array.from({ length: 50 }, (_, index) => ({ ...pendingApproval, id: `b${index}`, action_name: 'archive' }))
  const app = await mount('/approvals?id=a1', m9Manifest(), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/approvals/a1' ? { body: { data: pendingApproval, actors: NO_ACTORS } } : requestsReply(path, others))
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a1')
  assert.equal(app.dom.window.location.search, '')
  assert.match(app.$('[aria-label=Request]').textContent, /Publish/)
  assert.equal(app.$$('main [aria-current=true]').length, 0, "it isn't one of the listed rows")
})

test('a linked request follows its decision and leaves with ?id=', async () => {
  let decided = false
  const app = await mount('/approvals?id=a1', m9Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      decided = true
      return { body: { data: { ...pendingApproval, status: 'executed' }, actors: NO_ACTORS } }
    }
    if (path === '/approvals/a1') return { body: { data: decided ? { ...pendingApproval, status: 'executed' } : pendingApproval, actors: NO_ACTORS } }
    return { body: { data: decided || path.includes('status=executed') ? [] : [pendingApproval], actors: NO_ACTORS } }
  })
  await app.click(app.button('Approve and run'))
  await sleep(200)
  assert.ok(!app.button('Approve and run'), 'no decision buttons on a decided request')
  assert.match(app.$('main').textContent, /All caught up/)
  await app.click(app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Approvals'))
  await sleep(200)
  assert.equal(app.$$('main [aria-current=true]').length, 0, 'no pinned request without ?id=')
})

test('the dashboard opens with the governance tiles and shows dashboard metrics', async () => {
  const schema = withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), tile('agent_actions', 'Agent actions (24 h)'), tile('active_tokens', 'Active tokens'), dashboardItem()])
  const app = await mount('/', schema, (method, path) => {
    if (path === '/governance') return { body: governance({ waiting: { count: 2, oldest: new Date().toISOString() }, agent_actions: 5, refused: null, active_tokens: 0 }) }
    if (path === AWAITING) return { body: { data: metricItem() } }
    return incidental(method, path)
  })
  const tiles = app.$$('[data-slot^="governance:"]').map((slot) => slot.getAttribute('aria-label'))
  assert.deepEqual(tiles, ['Waiting for you', 'Agent actions (24 h)', 'Active tokens'], 'one slot per tile the manifest lists')
  const waiting = app.$('[data-slot="governance:waiting"] a')
  assert.equal(waiting.getAttribute('href'), '/admin/approvals')
  assert.match(waiting.innerHTML, /bg-warning-soft/)
  const tokens = app.$('[data-slot="governance:active_tokens"] a')
  assert.doesNotMatch(tokens.innerHTML, /bg-warning-soft/)
  assert.match(app.$('[aria-label="Awaiting review"]').textContent, /3/, 'the metric card')
  assert.doesNotMatch(app.$('main').textContent, /Signed in as/)
})

test('a token whose stored state is refused says so, with no mode it could act in', async () => {
  const rows = [tokenRecord({ access_mode: 'standard', mode_invalid: true }), tokenRecord({ id: 't2', name: 'other', access_mode: 'read_only', read_only: true, claims_invalid: true })]
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) => {
    if (method === 'GET' && path === '/tokens') return { body: { data: rows, actors: NO_ACTORS } }
    return incidental(method, path)
  })
  for (const row of app.$$('main tbody tr')) {
    assert.match(row.textContent, /Refused/)
    assert.doesNotMatch(row.textContent, /Active|Standard|read-only/)
  }
})

test('a tripped token shows its trip, and a person who may clear it does so after confirming', async () => {
  const tripped = { mode: 'read_only', at: new Date().toISOString(), reason: 'mutations_per_hour' }
  let cleared = false
  const row = () => tokenRecord(cleared ? {} : { tripped, can_clear_trip: true })
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) => {
    if (method === 'POST' && path === '/tokens/t1/clear-trip') {
      cleared = true
      return { body: { data: row() } }
    }
    if (method === 'GET' && path === '/tokens') return { body: { data: [row(), tokenRecord({ id: 't2', name: 'other', tripped, can_clear_trip: false })], actors: NO_ACTORS } }
    return incidental(method, path)
  })
  const [mine, theirs] = app.$$('main tbody tr')
  assert.match(mine.textContent, /Tripped/)
  assert.match(mine.textContent, /mutations_per_hour/, 'tripped reason is visible without hovering')
  assert.match(mine.querySelector('[title*="mutations_per_hour"]').getAttribute('title'), /froze it .*: it can only read until a person clears it/)
  assert.match(theirs.textContent, /Tripped/)
  assert.equal([...theirs.querySelectorAll('button')].some((button) => button.textContent === 'Clear trip'), false, 'no Clear where the server says no')
  await app.click([...mine.querySelectorAll('button')].find((button) => button.textContent === 'Clear trip'))
  assert.match(app.$('[role=dialog]').textContent, /mutations_per_hour/, 'clear-trip dialog shows why the token tripped')
  assert.match(app.$('[role=dialog]').textContent, /acts as .* again/)
  assert.equal(app.calls.filter((call) => call.method === 'POST').length, 0, 'nothing is sent before confirming')
  await app.click(dialogButton(app, 'Clear trip'))
  await waitFor(() => app.calls.some((call) => call.method === 'POST' && call.path === '/tokens/t1/clear-trip'))
  await waitFor(() => !/Tripped/.test(app.$$('main tbody tr')[0].textContent))
  assert.match(toastTexts(app).join(' '), /Trip cleared/)
})

test('the tokens tile warns while a guardrail holds a token, and says how many', async () => {
  const schema = withDashboard(m10Manifest(), [tile('active_tokens', 'Active tokens')])
  const app = await mount('/', schema, (method, path) => {
    if (path === '/governance') return { body: governance({ active_tokens: 4, tripped_tokens: 2 }) }
    return incidental(method, path)
  })
  const tokens = app.$('[data-slot="governance:active_tokens"] a')
  assert.match(tokens.innerHTML, /bg-warning-soft/)
  assert.match(tokens.textContent, /2 tripped by a guardrail/)
})

test('a destructive action confirms in red, and ⌘↵ runs a dialog form', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method) =>
    method === 'POST'
      ? { body: completed({ result: null, message: 'Purged.', tone: 'positive', visit: null, download: null }) }
      : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } })
  app.$$('tbody input[type=checkbox]')[0].click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Purge'))
  const submit = app.$('[role=dialog] button[type=submit]')
  assert.ok(/bg-critical/.test(submit.className), 'a red confirm button')
  // Without fields the dialog itself has focus: ⌘↵ must still run the action.
  app.dom.window.document.activeElement.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', metaKey: true, bubbles: true, cancelable: true }))
  await sleep(150)
  assert.equal(app.writes().length, 1)
  assert.ok(app.$('[role=dialog]') === null)
})

test('an approval that lasts under a minute says seconds', async () => {
  const schema = m10Manifest()
  schema.resources[0].actions[1].approval.ttl_seconds = 30
  const app = await mount('/resources/articles', schema, () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature']) } }))
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Feature'))
  assert.match(app.$('[role=dialog]').textContent, /expires in 30 seconds\./)
})

test('the inbox names people and bots and keeps the selection in the URL', async () => {
  const rows = [m11Approval('a1'), m11Approval('a2', { requested_by_id: 'user:2', requested_by_kind: 'human' })]
  const app = await mount('/approvals', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    return requestsReply(path, rows, m11Names)
  })
  const list = app.$('[aria-label=Requests]')
  const [bot, person] = [...list.querySelectorAll('li')]
  assert.match(bot.textContent, /moderator\s*bot/)
  assert.equal(bot.querySelector('[data-kind]').getAttribute('data-kind'), 'agent')
  assert.ok(bot.querySelector('[data-kind=agent]').className.includes('rounded-md'), 'a bot is a rounded square')
  assert.ok(person.querySelector('[data-kind=human]').className.includes('rounded-full'), 'a person is round')
  assert.ok(bot.querySelector('[title^="agent:9"]'), 'the raw id is on hover')
  assert.match(bot.textContent, /Publish · Story a1/)
  assert.match(app.$('[aria-label=Request]').textContent, /via|MCP/)
  await app.click(person.querySelector('button'))
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a2')
  assert.match(app.$('[aria-label=Request]').textContent, /Bob/)
})

test('j and k move, a approves, and the next request is selected after a decision', async () => {
  const rows = [m11Approval('a1'), m11Approval('a2'), m11Approval('a3')]
  let decided = null
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      decided = path
      return { body: { data: { ...rows[1], status: 'executed' }, actors: NO_ACTORS } }
    }
    const one = path.match(/^\/approvals\/(a\d)$/)
    if (one) {
      const row = rows.find((candidate) => candidate.id === one[1])
      return { body: { data: decided?.includes(one[1]) ? { ...row, status: 'executed', decision_kind: 'approved', decided_by_id: 'user:1' } : row, actors: m11Names } }
    }
    return { body: { data: decided ? rows.filter((row) => !decided.includes(row.id)) : rows, actors: m11Names } }
  })
  const key = async (name) => {
    app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: name, bubbles: true }))
    await sleep(250)
  }
  await key('j')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a2')
  await key('k')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a1')
  await key('j')
  await key('a')
  await sleep(200)
  assert.equal(decided, '/approvals/a2/approve')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a3', 'the next request is selected')
  assert.match(app.$('[role=status]')?.textContent ?? app.dom.window.document.body.textContent, /Ran/)
})

test('a held key decides one request, and still moves', async () => {
  const rows = ['a1', 'a2', 'a3'].map((id) => m11Approval(id))
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const gone = (id) => posts.some((post) => post.includes(`/${id}/`))
    const id = path.match(/^\/approvals\/(a\d)/)?.[1]
    if (method === 'POST') posts.push(path)
    if (id) {
      const row = rows.find((candidate) => candidate.id === id)
      return { body: { data: gone(id) ? { ...row, status: 'executed', decision_kind: 'approved', decided_by_id: 'user:1' } : row, actors: m11Names } }
    }
    return { body: { data: rows.filter((row) => !gone(row.id)), actors: m11Names } }
  })
  const key = async (name, repeat) => {
    app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: name, repeat, bubbles: true }))
    await sleep(120)
  }
  await key('a', false)
  for (let held = 0; held < 6; held++) await key('a', true)
  assert.deepEqual(posts, ['/approvals/a1/approve'])
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a2')
  await key('r', true)
  assert.equal(app.$('[role=dialog]'), null, 'a held R asks nothing')
  await key('j', true)
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a3', 'a held J moves')
})

test('a request that can\'t be undone is approved only from its dialog, by key or button', async () => {
  const row = m11Approval('a1', { side_effect: 'destructive' })
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') posts.push(path)
    return { body: { data: path.startsWith('/approvals/a1') ? row : [row], actors: NO_ACTORS } }
  })
  const dialog = () => app.$('[role=dialog]')
  const press = async () => {
    app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'a', bubbles: true }))
    await sleep(100)
  }
  for (const ask of [press, () => app.click(app.button('Approve and run'))]) {
    await ask()
    assert.match(dialog()?.textContent ?? '', /Run .+\?.*Story a1.*can't be undone/s)
    // The Enter still held from the button doesn't answer the dialog.
    const confirm = [...dialog().querySelectorAll('button')].find((button) => button.textContent === 'Approve and run')
    const held = new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', repeat: true, bubbles: true, cancelable: true })
    confirm.dispatchEvent(held)
    assert.ok(held.defaultPrevented)
    await app.click([...dialog().querySelectorAll('button')].find((button) => button.textContent === 'Cancel'))
    assert.deepEqual(posts, [])
  }
})

test('a request that expires behind its dialog is not decided', async () => {
  const row = m11Approval('a1', { side_effect: 'destructive', expires_at: new Date(Date.now() + 1500).toISOString() })
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') posts.push(path)
    return { body: { data: path.startsWith('/approvals/a1') ? row : [row], actors: NO_ACTORS } }
  })
  await app.click(app.button('Approve and run'))
  assert.ok(app.$('[role=dialog]'))
  await sleep(1700)
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent === 'Approve and run'))
  await sleep(100)
  assert.deepEqual(posts, [])
})

test('a destructive request runs once its dialog is confirmed', async () => {
  const row = m11Approval('a1', { side_effect: 'destructive' })
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') posts.push(path)
    const now = posts.length ? { ...row, status: 'executed', decision_kind: 'approved', decision: { can_decide: false, reason: null } } : row
    return { body: { data: path.startsWith('/approvals/a1') ? now : [now], actors: NO_ACTORS } }
  })
  await app.click(app.button('Approve and run'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent === 'Approve and run'))
  await sleep(200)
  assert.deepEqual(posts, ['/approvals/a1/approve'])
})

test('planned changes read before → after, collapse after three, and say when hidden', async () => {
  const changes = ['1', '2', '3', '4'].map((id) => ({ id, fields: { status: { before: 'draft', after: 'published' } } }))
  changes[1] = { id: '2', fields: {} }
  const row = m11Approval('a1', {
    target_ids: ['1', '2', '3', '4'],
    diff_preview: { targets: [{ id: 1, title: 'One', status: 'draft', body: 'x' }], changes, changes_columns: ['status'] },
  })
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: row, actors: NO_ACTORS } : { data: [row], actors: NO_ACTORS } }))
  const detail = app.$('[aria-label=Request]')
  assert.match(detail.textContent, /What will change/)
  assert.match(detail.textContent, /draft→published/i)
  assert.match(detail.textContent, /No change to this article/)
  assert.ok(app.button('Show 1 more'), 'the fourth target is collapsed')
  assert.doesNotMatch(detail.textContent, /Body/, 'unchanged fields of the record are collapsed')

  const hidden = m11Approval('a1', { diff_preview: { targets: [{ id: 1, title: 'One' }], changes_hidden: 2 } })
  const other = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: hidden, actors: NO_ACTORS } : { data: [hidden], actors: NO_ACTORS } }))
  assert.match(other.$('[aria-label=Request]').textContent, /Some planned changes are hidden from you/)
})

test('a planned value is only read until it ran: no image loads from it and it links nowhere', async () => {
  const schema = m11Schema()
  for (const [name, type] of [['picture', 'image_url'], ['site', 'url'], ['mail', 'email'], ['notes', 'markdown']]) schema.resources[0].fields.push(field(name, { type: 'string' }, { display: { type }, hints: { copyable: true } }))
  schema.resources[0].fields.push(field('summary', { type: 'string' }, { hints: { truncate: 20 } }))
  const after = { picture: 'https://evil.test/pixel.png', site: 'https://evil.test/x', mail: 'a@evil.test', notes: '[a link](https://evil.test/y)', summary: 'A proposed summary that is well over twenty characters long' }
  const fields = Object.fromEntries(Object.entries(after).map(([name, value]) => [name, { before: name === 'summary' ? 'An existing summary that is also well over twenty characters long' : null, after: value }]))
  const plan = async (extra) => {
    const row = m11Approval('a1', { diff_preview: { targets: [{ id: 1, title: 'One' }], changes: [{ id: 1, fields }] }, ...extra })
    const app = await mount('/approvals/a1', schema, (_, path) => requestsReply(path, [row]))
    return [...app.$$('main section')].find((section) => /What will change/.test(section.textContent))
  }
  for (const status of ['pending', 'rejected']) {
    const shown = await plan({ status })
    for (const value of Object.values(after)) assert.ok(shown.textContent.includes(value), value)
    assert.equal(shown.querySelectorAll('img, a, button').length, 0, status)
  }
  assert.equal((await plan({ status: 'executed' })).querySelectorAll('img').length, 1, 'what ran shows as on the record')
})

test('a request you can\'t decide says why instead of offering buttons', async () => {
  const row = m11Approval('a1', { decision: { can_decide: false, reason: 'Needs Editor.' } })
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: row, actors: NO_ACTORS } : { data: [row], actors: NO_ACTORS } }))
  assert.equal(app.button('Approve and run'), undefined)
  assert.match(app.$('[aria-label=Request]').textContent, /Needs Editor\./)
})

test('history says what happened in words', async () => {
  const decided = (id, extra) => m11Approval(id, { status: 'rejected', decision: { can_decide: false, reason: null }, decided_by_id: 'user:2', ...extra })
  const rows = [
    decided('h1', { status: 'executed', decision_kind: 'approved' }),
    decided('h2', { decision_kind: 'rejected', decision_reason: 'Needs another pass' }),
    decided('h3', { decision_kind: 'refused', approved_by_id: 'user:2' }),
    decided('h4', { status: 'stale', decision_kind: 'stale' }),
    decided('h5', { status: 'expired', decision_kind: 'expired', decided_by_id: null }),
    decided('h6', { status: 'failed', decision_kind: 'failed', decision_reason: 'It failed when it ran.' }),
  ]
  const app = await mount('/approvals?view=history', m11Schema(), (method, path) => (shellRead(method, path)
    ? incidental(method, path)
    : { body: { data: path.startsWith('/approvals/') ? rows.find((row) => path === `/approvals/${row.id}`) : rows, actors: m11Names } }))
  assert.ok(app.calls.some((call) => call.path.startsWith('/approvals?view=history')))
  const lines = [...app.$('[aria-label=Requests]').querySelectorAll('li')].map((item) => item.textContent)
  assert.match(lines[0], /Ran · approved by Bob/)
  assert.match(lines[1], /Rejected by Bob: “Needs another pass”/)
  assert.match(lines[2], /Didn't run: no longer allowed when Bob approved it/)
  assert.match(lines[3], /Didn't run: the article changed after the request/)
  assert.match(lines[4], /Didn't run: expired/)
  assert.match(lines[5], /Failed: It failed when it ran\./)
})

test('a stale request says why by its title, and an app\'s own code reads humanized', async () => {
  const stale = (id, reason) => m11Approval(id, { status: 'stale', decision: { can_decide: false, reason: null }, decision_kind: 'stale', decided_by_id: 'user:2', decision_reason: reason })
  const rows = [stale('s1', 'contract_changed'), stale('s2', 'contract_missing'), stale('s3', 'limits_changed'), stale('s4', 'stale'), stale('s5', 'approval_required'), stale('s6', 'target_modified'), stale('s7', 'quota_spent')]
  const app = await mount('/approvals?view=history', m11Schema(), (method, path) => (shellRead(method, path)
    ? incidental(method, path)
    : { body: { data: path.startsWith('/approvals/') ? rows.find((row) => path === `/approvals/${row.id}`) : rows, actors: m11Names } }))
  const lines = [...app.$('[aria-label=Requests]').querySelectorAll('li')].map((item) => item.textContent)
  assert.match(lines[0], /Didn't run · Action changed/)
  assert.match(lines[1], /Didn't run · Requested before an upgrade/)
  assert.match(lines[2], /Didn't run · Limits changed/)
  assert.match(lines[3], /Didn't run · Import settings changed/)
  assert.match(lines[4], /Didn't run · Needs approval/)
  assert.match(lines[5], /Didn't run: the article changed after the request/)
  assert.match(lines[6], /Didn't run · Quota spent/)
})

test('the audit log reads as sentences by day, with titles, names, and the outcome only when it matters', async () => {
  const yesterday = new Date(Date.now() - 86_400_000).toISOString()
  const rows = [
    auditRow(),
    auditRow({ id: 'e2', event: 'approval.executed', actor_id: 'user:1', actor_kind: 'human', approved_by_id: 'user:1', requested_by_id: 'agent:9', requested_by_kind: 'agent', action_name: 'publish', surface: 'web', created_at: yesterday }),
    auditRow({ id: 'e3', event: 'resource.deleted', outcome: 'denied', subject_title: null, subject_id: '12', created_at: yesterday }),
    auditRow({ id: 'e4', event: 'action.executed', action_name: 'publish', subject_title: null, subject_id: null, record_id: null, outcome: 'denied', created_at: yesterday }),
    auditRow({ id: 'e5', event: 'resource.updated', outcome: 'denied', subject_title: null, subject_id: null, record_id: null, created_at: yesterday }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 3, actors: m11Names } } : incidental(method, path)))
  const groups = app.$$('main section h2').map((heading) => heading.textContent)
  assert.deepEqual(groups, ['Today', 'Yesterday'])
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /moderator changed title on Hello, backroom/i)
  assert.ok(app.$('main section li a[href="/admin/resources/articles/records/7"]'), 'the title links to the record')
  assert.match(lines[0], /MCP/)
  assert.doesNotMatch(lines[0], /ok/i, 'no outcome when it was fine')
  assert.match(lines[1], /Ada Admin approved Publish on Hello, backroom · requested by moderator/)
  assert.match(lines[2], /moderator was refused deleting Article #12/)
  assert.match(lines[2], /refused/)
  assert.match(lines[3], /moderator was refused running Publish/)
  assert.match(lines[4], /moderator was refused changing an article/, 'never "this article" on the audit page')
})

test('expiries, exports, and token changes read as sentences', async () => {
  const rows = [
    auditRow({ id: 'x1', event: 'approval.expired', actor_id: 'system', actor_kind: 'service', surface: 'system', outcome: 'expired', action_name: 'publish', requested_by_id: 'agent:9', requested_by_kind: 'agent', before: { target_ids: ['7'] }, after: null }),
    auditRow({ id: 'x2', event: 'resource.exported', actor_id: 'user:1', actor_kind: 'human', surface: 'web', subject_id: null, subject_title: null, record_id: null, before: null, after: { format: 'csv', rows: 12 } }),
    auditRow({ id: 'x3', event: 'token.minted', actor_id: 'user:1', actor_kind: 'human', surface: 'web', resource_slug: null, subject_id: null, subject_title: 'Release bot', record_id: 'tok-9', before: null, after: { name: 'Release bot', actor_id: 'agent:release', actor_kind: 'agent', roles: ['admin'] } }),
    auditRow({ id: 'x4', event: 'token.revoked', actor_id: 'console', actor_kind: 'service', surface: 'cli', resource_slug: null, subject_id: null, subject_title: 'Release bot', record_id: 'tok-9', before: null, after: { name: 'Release bot', actor_id: 'agent:release', actor_kind: 'agent', roles: ['admin'] } }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 4, actors: m11Names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /moderator's request to run Publish on Hello, backroom expired before anyone decided/)
  assert.match(lines[0], /expired/)
  assert.match(lines[1], /Ada Admin exported articles \(12 rows\)/)
  assert.match(lines[2], /Ada Admin created the token “Release bot” for agent:release/)
  assert.match(lines[3], /console revoked the token “Release bot” of agent:release/)
  await app.click(app.button('Filter'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Outcome'))
  const expired = [...app.$('[role=group][aria-label=Outcome]').querySelectorAll('button')].find((button) => button.textContent.includes('Expired'))
  assert.ok(expired, 'the outcome filter offers Expired')
  await app.click(expired)
  assert.equal(app.dom.window.location.search, '?outcome=expired')
})

test('a fully hidden relation event reads as the placeholder, with its actor and record', async () => {
  const rows = [
    auditRow({ id: 'r1', event: 'relation.attached', before: null, after: { redacted: "Changed related items you can't see" } }),
  ]
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 1, actors: m11Names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /moderator · Changed related items you can't see on Hello, backroom/)
  assert.ok(app.$('main section li a[href="/admin/resources/articles/records/7"]'), 'the record still links')
})

test('the event filter offers every event the server writes', async () => {
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: [], page: 1, per_page: 50, total: 0, actors: m11Names } } : incidental(method, path)))
  await app.click(app.button('Filter'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Event'))
  // The values open in the menu itself; a single pick applies and closes it.
  const rows = app.$$('[role=dialog] [role=group][aria-label=Event] button')
  const offered = rows.map((row) => row.textContent)
  for (const event of ['token.minted', 'token.revoked', 'resource.exported', 'approval.expired']) assert.ok(offered.includes(event), `${event}: ${offered.join('|')}`)
  assert.ok(!offered.includes('token.created'), 'no event the server never writes')
  await app.click(rows.find((row) => row.textContent === 'token.minted'))
  assert.ok(app.$('[role=dialog]') === null, 'a single pick closes the menu')
  assert.ok(app.calls.some((call) => call.path === '/audit?event=token.minted&per_page=50'), app.calls.map((call) => call.path).join(' '))
  const select = app.$('select[aria-label=Event]')
  assert.deepEqual([...select.options].map((option) => option.value).slice(1), offered.slice(1), 'its chip offers the same events')
  await choose(app, select, 'resource.exported')
  assert.ok(app.calls.some((call) => call.path === '/audit?event=resource.exported&per_page=50'), app.calls.map((call) => call.path).join(' '))
})

test('only people read the audit log: no Audit log link for an admin service', async () => {
  const schema = m10Manifest()
  schema.actor = { ...schema.actor, id: 'service:root', kind: 'service', is_admin: true, can_manage_tokens: false, can_read_audit: false }
  const app = await mount('/', schema, incidental)
  assert.ok(!app.$$('nav a').some((anchor) => anchor.textContent.trim().startsWith('Audit')), 'no Audit log in the sidebar')
})

test('audit filters are chips in the URL, and the sheet shows the diff and the trace', async () => {
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: [auditRow({ before: { title: 'Hello', secret: '[REDACTED]' }, after: { title: 'Hello, backroom', secret: '[REDACTED]' } })], page: 1, per_page: 50, total: 1, actors: m11Names } } : incidental(method, path)))
  await app.click(app.button('Filter'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Outcome'))
  const values = () => app.$('[role=dialog] [role=group][aria-label=Outcome]')
  const depth = app.dom.window.history.length
  await app.click(values().querySelectorAll('button')[1])
  assert.equal(app.dom.window.location.search, '?outcome=denied')
  assert.ok(app.calls.some((call) => call.path === '/audit?outcome=denied&per_page=50'), app.calls.map((call) => call.path).join(' '))
  assert.ok(values(), 'the values stay open while picking')
  await app.click(values().querySelectorAll('button')[2])
  assert.equal(app.dom.window.location.search, '?outcome=denied,error')
  assert.equal(app.dom.window.history.length, depth + 1, 'one history entry for the visit')
  assert.equal(values().querySelectorAll('button[aria-pressed=true]').length, 2)
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === null, 'Escape closes it')
  await app.click(app.$('[role=group][aria-label=Outcome]').querySelectorAll('button')[0])
  assert.equal(app.dom.window.location.search, '?outcome=ok,denied,error', 'the chip toggles too')
  await app.click(app.$('[role=group][aria-label=Outcome]').querySelectorAll('button')[0])
  assert.equal(app.dom.window.location.search, '?outcome=denied,error')
  await app.click(app.$('button[aria-label="Remove Outcome"]'))
  assert.equal(app.dom.window.location.search, '')

  await app.click(app.$('button[aria-label="Details"]'))
  const sheet = app.$('[role=dialog]')
  assert.match(sheet.querySelector("h2").textContent, /moderator changed title on Hello, backroom/i)
  const diff = sheet.querySelector('[aria-label=Changes]').textContent
  assert.match(diff, /Hello→Hello, backroom/)
  assert.doesNotMatch(diff, /REDACTED/)
  await app.click([...sheet.querySelectorAll('button')].find((button) => button.textContent === 'Show all events in this trace'))
  assert.equal(app.dom.window.location.search, '?trace=trace-1')
})

test('governance tiles link to the audit over the server\'s window', async () => {
  const window = { from: '2026-03-01T10:00:00Z', to: '2026-03-02T10:00:00Z' }
  const app = await mount('/', withDashboard(m10Manifest(), [tile('agent_actions', 'Agent actions (24 h)'), tile('refused', 'Refused (24 h)')]), (method, path) => {
    if (path === '/governance') return { body: governance({ waiting: null, agent_actions: 4, agent_outcomes: ['ok', 'error', 'pending_approval', 'expired'], refused: 2, active_tokens: null, window }) }
    return incidental(method, path)
  })
  const links = Object.fromEntries(app.$$('[data-slot^="governance:"] a').map((link) => [link.closest('[data-slot]').getAttribute('aria-label'), link.getAttribute('href')]))
  const from = encodeURIComponent(window.from)
  const to = encodeURIComponent(window.to)
  assert.equal(links['Refused (24 h)'], `/admin/audit?outcome=denied&from=${from}&to=${to}`)
  assert.equal(links['Agent actions (24 h)'], `/admin/audit?actor_kind=agent&outcome=ok,error,pending_approval,expired&from=${from}&to=${to}`, 'the outcomes the server counted')
})

test('pending reads as info, and the title counts what waits for you', async () => {
  const app = await mount('/approvals/a1', m11Schema(), (_, path) => {
    if (path === '/inbox') return { body: inbox({ approvals_waiting: 3 }) }
    if (path === '/approvals/a1') return { body: { data: m11Approval('a1'), actors: NO_ACTORS } }
    return { body: { data: [m11Approval('a1')], actors: NO_ACTORS } }
  })
  const badge = app.$$('[aria-label=Request] span').find((span) => span.textContent === 'Pending')
  assert.ok(badge?.className.includes('bg-info-soft'), badge?.className)
  // Earlier tests' apps keep timers that may rename the shared document, so match the shape.
  for (let tries = 0; tries < 20 && !app.dom.window.document.title.startsWith('(3) '); tries++) await sleep(50)
  assert.match(app.dom.window.document.title, /^\(3\) .+ · Test$/)
})

test('a decision never lands on the request you just moved away from', async () => {
  const rows = [m11Approval('a1'), m11Approval('a2'), m11Approval('a3')]
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      posts.push(path)
      return { body: { data: rows[0], actors: NO_ACTORS } }
    }
    if (path === '/approvals/a2') return { body: { data: rows[1], actors: NO_ACTORS }, delay: 400 }
    const one = path.match(/^\/approvals\/(a\d)$/)
    if (one) return { body: { data: rows.find((row) => row.id === one[1]), actors: NO_ACTORS } }
    return { body: { data: rows, actors: NO_ACTORS } }
  })
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'j', bubbles: true }))
  await sleep(50)
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a2')
  assert.match(app.$('[aria-label=Request] h2').textContent, /Story a2/, 'the list row shows at once')
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'a', bubbles: true }))
  await sleep(600)
  assert.deepEqual(posts, ['/approvals/a2/approve'])
})

test('a confirmed decision is reported even if reloading it fails, with the decider named', async () => {
  const row = m11Approval('a1')
  let posted = false
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      posted = true
      return { body: { data: { ...row, status: 'executed', decision_kind: 'approved', decided_by_id: 'user:5' }, actors: { human: { 'user:5': 'Eve Approver' }, agent: {}, service: {} } } }
    }
    if (path === '/approvals/a1') return posted ? { status: 503, body: { error: { code: 'busy', message: 'Busy.' } } } : { body: { data: row, actors: m11Names } }
    return { body: { data: posted ? [] : [row], actors: m11Names } }
  })
  await app.click(app.button('Approve and run'))
  await sleep(200)
  const text = app.dom.window.document.body.textContent
  assert.match(text, /Ran · approved by Eve Approver/)
  assert.doesNotMatch(text, /not recorded/)
})

test('deciding the last request on a later page goes back to the requests before it', async () => {
  const first = Array.from({ length: 25 }, (_, index) => m11Approval(`p${index}`))
  const last = m11Approval('z1')
  let decided = false
  const app = await mount('/approvals', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      decided = true
      return { body: { data: { ...last, status: 'executed', decision_kind: 'approved' }, actors: NO_ACTORS } }
    }
    if (path === '/approvals/z1') return { body: { data: decided ? { ...last, status: 'executed', decision_kind: 'approved' } : last, actors: NO_ACTORS } }
    if (path.startsWith('/approvals/')) return requestsReply(path, first)
    if (/[?&]page=2(&|$)/.test(path)) return { body: { data: decided ? [] : [last], page: 2, per_page: 25, has_more: false, actors: NO_ACTORS } }
    return { body: { data: first, page: 1, per_page: 25, has_more: !decided, actors: NO_ACTORS } }
  })
  await app.click(app.button('Next'))
  assert.match(app.$('[aria-label=Requests]').textContent, /Story z1/)
  await app.click(app.button('Approve and run'))
  await sleep(400)
  assert.doesNotMatch(app.$('main').textContent, /All caught up/)
  assert.match(app.$('[aria-label=Requests]').textContent, /Story p0/)
})

test('provenance offers the trace and the requester\'s activity to audit readers', async () => {
  const row = m11Approval('a1')
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: row, actors: m11Names } : { data: [row], actors: m11Names } }))
  const detail = app.$('[aria-label=Request]')
  assert.ok(detail.querySelector('button[aria-label="Copy trace id"]'))
  assert.equal(detail.querySelector('a[href^="/admin/audit?trace="]')?.getAttribute('href'), '/admin/audit?trace=abcdef1234567890')
  assert.equal([...detail.querySelectorAll('a')].find((link) => link.textContent === 'Their activity')?.getAttribute('href'), '/admin/audit?actor=agent%3A9&actor_kind=agent')
  const sidebar = app.$$('aside nav a').map((link) => link.textContent.trim())
  assert.deepEqual(sidebar.slice(0, 2), ['Dashboard', 'Approvals'], 'Approvals sits under Dashboard')
})

test('an audit row opens its sheet, and the title link is the record even when a name matches it', async () => {
  const row = auditRow({ id: 'e9', event: 'approval.executed', actor_id: 'user:1', actor_kind: 'human', approved_by_id: 'user:1', requested_by_id: 'user:2', requested_by_kind: 'human', action_name: 'publish', subject_title: 'Bob', subject_id: '7' })
  const app = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: [row], page: 1, per_page: 50, total: 1, actors: m11Names } } : incidental(method, path)))
  const line = app.$('main section li')
  assert.match(line.textContent, /Ada Admin approved Publish on Bob · requested by Bob/)
  const links = [...line.querySelectorAll('a')]
  assert.equal(links.length, 1)
  assert.equal(links[0].previousSibling?.textContent ?? '', 'Ada Admin approved Publish on ', 'the link is the subject, not the requester')
  assert.ok(line.querySelector('[title="user:1 · human; requested by user:2 · human"]'), 'both ids on hover')
  await app.click(line.querySelector('time'))
  assert.ok(app.$('[role=dialog]'), 'clicking the row opens the sheet')
})

test('a request that fails to load is not decidable from its list row', async () => {
  const rows = [m11Approval('a1'), m11Approval('a2')]
  const app = await mount('/approvals/a2', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/approvals/a2') return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path === '/approvals/a1') return { body: { data: rows[0], actors: NO_ACTORS } }
    return { body: { data: rows, actors: NO_ACTORS } }
  })
  assert.match(app.$('main').textContent, /Request not found/)
  assert.equal(app.button('Approve and run'), undefined)
})

test('a failed decision keeps its message after the request reloads', async () => {
  const row = m11Approval('x9')
  const app = await mount('/approvals/x9', m11Schema(), (method, path) => {
    if (method === 'POST') return { status: 503, body: { error: { code: 'busy', message: 'The database is busy.' } } }
    if (path === '/approvals/x9') return { body: { data: row, actors: NO_ACTORS } }
    return incidental(method, path)
  })
  await app.click(app.button('Approve and run'))
  await sleep(300)
  assert.match(app.$('[aria-label=Request]').textContent, /The database is busy\./)
})

test('their activity filters by kind as well as id, and odd names never move the record link', async () => {
  const row = m11Approval('a1')
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/a1' ? { data: row, actors: NO_ACTORS } : { data: [row], actors: NO_ACTORS } }))
  const link = [...app.$('[aria-label=Request]').querySelectorAll('a')].find((anchor) => anchor.textContent === 'Their activity')
  assert.equal(link.getAttribute('href'), '/admin/audit?actor=agent%3A9&actor_kind=agent')

  const odd = { human: { 'user:1': 'Ada' }, agent: {}, service: {} }
  const audit = auditRow({ event: 'approval.executed', actor_id: 'user:1', actor_kind: 'human', approved_by_id: 'user:1', requested_by_id: 'agent:9', requested_by_kind: 'agent', action_name: 'publish', subject_title: 'Printer' })
  const page = await mount('/audit', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/audit') ? { body: { data: [audit], page: 1, per_page: 50, total: 1, actors: odd } } : incidental(method, path)))
  const line = page.$('main section li')
  assert.match(line.textContent, /Ada approved Publish on Printer/)
  const anchor = line.querySelector('a')
  assert.equal(anchor.textContent, 'Printer')
  assert.equal(anchor.previousSibling?.textContent, 'Ada approved Publish on ')
})

test('a gated action refreshes the approvals count once', async () => {
  let waiting = 0
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ approvals_waiting: ++waiting }) }
    if (method === 'POST') return { status: 202, body: awaiting('a1') }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature']) } }
  })
  const before = waiting
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Feature'))
  await app.click(app.button('Request approval'))
  await sleep(200)
  assert.equal(waiting - before, 1, 'one refetch per request, not two')
})

test('paging commits at once: the old rows dim, inert, and the footer dims with them', async () => {
  const app = await mount('/audit', m10Manifest(), (method, path) => {
    if (path.startsWith('/audit?page=2')) return { body: auditPage(auditRows('p2-', 3), { page: 2, total: 53 }), delay: 200 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('p1-', 50), { total: 53 }) }
    return incidental(method, path)
  })
  app.$('button[aria-label="Next page"]').click()
  await sleep(10)
  assert.equal(app.dom.window.location.search, '?page=2', 'the URL changed at once')
  assert.equal(app.$('[data-list-status]').textContent, '53 events', 'loading writes nothing over the total')
  assert.equal(app.$('button[aria-label="Next page"]').disabled, true, 'Next waits for the new page')
  await sleep(70)
  const stale = app.$('[data-stale]')
  assert.ok(stale, 'dimmed after 50 ms')
  assert.equal(stale.getAttribute('aria-busy'), 'true')
  assert.match(stale.textContent, /p1-0/)
  assert.ok(app.$('[data-list-status]').classList.contains('stale-change'))
  await sleep(250)
  assert.ok(app.$('[data-stale]') === null)
  assert.match(app.$('main').textContent, /p2-0/)
})

test('the inbox neither auto-selects nor takes shortcuts while it shows another view\'s rows', async () => {
  const app = await mount('/approvals', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.includes('view=history')) return { body: { data: [approvalWith('r1', 'rejected')], actors: NO_ACTORS }, delay: 300 }
    if (path.startsWith('/approvals/')) return { body: { data: m11Approval('a1'), actors: NO_ACTORS } }
    return { body: { data: [m11Approval('a1'), m11Approval('a2')], actors: m11Names } }
  })
  assert.ok(app.$('[aria-label=Request]'), 'the first request is selected')
  app.$$('[role=tab]').find((tab) => tab.textContent === 'History').click()
  await sleep(80)
  assert.ok(app.$('[aria-label=Request]') === null, 'no auto-selection from previous rows')
  assert.ok(app.$('[aria-label=Requests] button').disabled, 'previous rows are inert')
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'j', bubbles: true }))
  await sleep(30)
  assert.equal(app.dom.window.location.pathname, '/admin/approvals')
  await sleep(300)
  assert.match(app.$('[aria-label=Requests]').textContent, /Rejected/)
})

test('a denied revisit 350 ms later still clears what was shown', async () => {
  let denied = false
  const app = await mount('/audit', m10Manifest(), (method, path) => {
    if (path.startsWith('/audit')) return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : { body: auditPage(auditRows('cached', 1)) }
    return incidental(method, path)
  })
  assert.match(app.$('main').textContent, /cached0/)
  go(app, 'Tokens')
  await sleep(350)
  denied = true
  go(app, 'Audit')
  await sleep(200)
  assert.doesNotMatch(app.$('main').textContent, /cached0/)
  assert.match(app.$('main').textContent, /No\./)
})

test('row counts live in memory only', async () => {
  const app = await mount('/audit', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage(auditRows('a', 3)) } : incidental(method, path)))
  const keys = Array.from({ length: app.dom.window.sessionStorage.length }, (_, index) => app.dom.window.sessionStorage.key(index))
  assert.deepEqual(keys.filter((key) => key !== 'backroom:main:schema'), [])
})

test('a denial closes the audit sheet and drops its copy of the row', async () => {
  const row = auditRow({ id: 'secret', actor_id: 'user:secret', actor_kind: 'human', subject_title: 'Classified', created_at: new Date().toISOString() })
  let denied = false
  const app = await mount('/audit', m10Manifest(), (method, path) => {
    if (path === '/inbox') return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : { body: inbox() }
    if (path.startsWith('/audit')) return { body: auditPage(denied ? [] : [row]) }
    return incidental(method, path)
  })
  await app.click(app.$('button[aria-label="Details"]'))
  assert.match(app.$('[role=dialog]').textContent, /Classified|secret/)
  denied = true
  deny(app)
  await sleep(150)
  assert.ok(app.$('[role=dialog]') === null, 'the sheet is closed')
  // The audit list read again under the new authorization: the row no longer answers.
  assert.doesNotMatch(app.dom.window.document.body.textContent, /Classified|user:secret/)
})

test('at most four polls run at once, and none go out while hidden', async () => {
  const ids = ['p1', 'p2', 'p3', 'p4', 'p5', 'p6']
  let running = 0
  let peak = 0
  const schema = withDashboard(m10Manifest(), ids.map((id) => widgetSlot(id, 'value', { poll: 5 })))
  const app = await mount('/', schema, (method, path) => {
    const id = ids.find((candidate) => path.startsWith(`/widgets/${candidate}`))
    if (!id) return incidental(method, path)
    const polls = app.calls.filter((call) => call.path.startsWith(`/widgets/${id}`)).length
    if (polls === 1) return { body: { data: widgetItem(id, valueCard(1)) } }
    running++
    peak = Math.max(peak, running)
    setTimeout(() => running--, 1500)
    return { body: { data: widgetItem(id, valueCard(2)) }, delay: 1500 }
  })
  const pollCount = () => app.calls.filter((call) => ids.some((id) => call.path.startsWith(`/widgets/${id}`))).length - ids.length
  for (let waited = 0; pollCount() === 0 && waited < 7000; waited += 20) await sleep(20)
  await sleep(100)
  assert.ok(pollCount() <= 4, `${pollCount()} polls started together`)
  // Hidden while the rest wait for a slot: they must not go out.
  Object.defineProperty(app.dom.window.document, 'hidden', { value: true, configurable: true })
  app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
  const before = pollCount()
  await sleep(2000)
  assert.equal(pollCount(), before, 'nothing dispatched while hidden')
  assert.ok(peak <= 4, `peak ${peak}`)
  Object.defineProperty(app.dom.window.document, 'hidden', { value: false, configurable: true })
  app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
  await sleep(200)
  assert.ok(pollCount() > before, 'the waiting items go out once visible')
  assert.ok(peak <= 4, `peak ${peak}`)
})

// --- Measured CLS found column widths that followed content ----------------------------------

test('list and token tables have fixed columns, so arriving rows never move the headers', async () => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true }),
      field('views', { type: 'integer' }, { show_in_list: true }),
    ],
  })
  schema.resources[0].title_field = 'title'
  const list = await mount('/resources/articles', schema, () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} }, delay: 400 }), { settle: 60 })
  const table = list.$('main table')
  assert.match(table.className, /table-fixed/, 'fixed layout before any row arrives')
  assert.equal(table.querySelectorAll('colgroup col').length, table.querySelectorAll('thead th').length, 'one fixed width per column')
  const tokens = await mount('/tokens', manifest({ fields: [] }), () => ({ body: { data: [], actors: NO_ACTORS }, delay: 400 }), { settle: 60 })
  assert.match(tokens.$('main table').className, /table-fixed/)
  assert.equal(tokens.$$('main table colgroup col').length, 7)
})

test('laravel-rust 0.3: a write\'s CSRF token mismatch asks for a reload and is no refusal: nothing revalidates', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (method === 'DELETE') return csrfMismatch
    if (path.startsWith('/resources/articles/count')) return { body: { total: 5, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const lists = () => app.calls.filter((call) => /^\/resources\/articles\?/.test(call.path)).length
  const before = lists()
  await deleteFirstRow(app)
  await sleep(100)
  assert.equal(app.writes().length, 1)
  assert.equal(lists(), before, 'the list is not read again: the actor\'s access did not change')
  assert.match(app.dom.window.document.body.textContent, /This page has expired\. Reload it and try again\./)
  assert.doesNotMatch(app.dom.window.document.body.textContent, /CSRF token mismatch/)
})

test('an executed approval shows its stored open link', async () => {
  const spa = m11Approval('h1', { status: 'executed', decision_kind: 'approved', decided_by_id: 'user:2', decision: { can_decide: false, reason: null }, result: { message: 'Refunded.', open: { href: '/admin/resources/articles/records/1', external: false, spa: '/resources/articles/records/1' } } })
  const app = await mount('/approvals/h1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/h1' ? { data: spa, actors: NO_ACTORS } : { data: [spa], actors: NO_ACTORS } }))
  const link = [...app.$('[aria-label=Request]').querySelectorAll('a')].find((anchor) => anchor.textContent === 'Open')
  assert.ok(link, app.$('[aria-label=Request]').innerHTML)
  assert.match(link.getAttribute('href'), /\/resources\/articles\/records\/1$/)

  const external = m11Approval('h2', { status: 'executed', decision_kind: 'approved', decided_by_id: 'user:2', decision: { can_decide: false, reason: null }, result: { open: { href: 'https://pay.example.com/r/1', external: true, spa: null } } })
  const other = await mount('/approvals/h2', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: path === '/approvals/h2' ? { data: external, actors: NO_ACTORS } : { data: [external], actors: NO_ACTORS } }))
  const out = [...other.$('[aria-label=Request]').querySelectorAll('a')].find((anchor) => anchor.getAttribute('href') === 'https://pay.example.com/r/1')
  assert.ok(out, other.$('[aria-label=Request]').innerHTML)
  assert.equal(out.rel, 'noopener noreferrer')
  assert.equal(out.target, '_blank')
  assert.match(out.textContent, /Open pay\.example\.com/)
})

test('a built-in sent for approval closes with a toast, and the page stays where it is', async () => {
  const app = await mount('/resources/articles/records/1?trashed=1', withTrash(m9Manifest()), (method, path) => {
    if (method === 'POST') return { status: 202, body: awaiting('ap-7', { expires_at: new Date(Date.now() + 3_600_000).toISOString() }) }
    if (path === '/resources/articles/records/1?with=pending&trashed=with') return trashedReply()
    return incidental(method, path)
  })
  toastTexts(app)
  for (const label of ['Restore', 'Delete permanently']) {
    await app.click(app.$$('[data-record-actions] button').find((button) => button.textContent.trim() === label))
    await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === label))
    await sleep(200)
    assert.equal(app.dom.window.location.pathname + app.dom.window.location.search, '/admin/resources/articles/records/1?trashed=1', `${label}: no navigation`)
    assert.ok(app.$('[role=dialog]') === null, label)
    assert.ok(toastTexts(app).some((text) => text.startsWith(`${label} sent for approval`) && /within 1 hour/.test(text)), label)
  }
})

test('approving a purge drops its records as a direct purge does', async () => {
  const purge = m11Approval('a1', { action_name: '@force_delete', side_effect: 'destructive' })
  const app = await mount('/approvals', withTrash(m11Schema()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') return { body: { data: { ...purge, status: 'executed', resource_slug: 'articles', target_ids: ['1'], decision: { can_decide: false, reason: null } }, actors: NO_ACTORS } }
    if (path === '/approvals/a1') return { body: { data: purge, actors: m11Names } }
    if (path.startsWith('/resources/articles/records/1')) return recordReply()
    return { body: { data: [purge], page: 1, per_page: 25, has_more: false, actors: m11Names } }
  })
  const cache = cacheApi(app)
  const key = ['record', 'articles', '1', '?with=pending']
  await cache.load(key, '/resources/articles/records/1?with=pending')
  // A mounted reader of the record (a page in another pane, say).
  const release = cache.mount(key, '/resources/articles/records/1?with=pending')
  const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith('/resources/articles/records/1')).length
  const before = reads()
  await app.click(app.button('Approve and run'))
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent === 'Approve and run').click()
  await sleep(400)
  assert.ok(app.writes().some((write) => write.path === '/approvals/a1/approve'), 'approved')
  assert.equal(reads(), before, 'no read of the purged record')
  assert.equal(cache.peek(key), null, 'its key is dropped')
  release()
})

/** Mounts readers of every key the write classification may touch, and returns the GETs sent after `run`. */
async function rereads(app, run) {
  const cache = cacheApi(app)
  const keys = [
    [['list', 'articles', '?count=false'], '/resources/articles?count=false'],
    [['count', 'articles', ''], '/resources/articles/count'],
    [['run', '', 'r1'], '/runs/r1'],
    [['run', '', 'r2'], '/runs/r2'],
    [RUNS_ACTIVE, '/runs?status=active'],
    [['inbox', ''], '/inbox'],
    [['notifications', '', ''], '/notifications?limit=20'],
    [['badges', ''], '/badges'],
  ]
  const releases = []
  for (const [key, url] of keys) {
    await cache.load(key, url)
    releases.push(cache.mount(key, url))
  }
  let written = 0
  const count = () => written++
  app.dom.window.addEventListener('backroom:written', count)
  const before = app.calls.length
  await run(cache).catch(() => undefined)
  await sleep(120)
  app.dom.window.removeEventListener('backroom:written', count)
  for (const release of releases) release()
  return { gets: app.calls.slice(before).filter((call) => call.method === 'GET').map((call) => call.path).sort(), written }
}

test('dry run, cancel and mark-read never refetch the panel; each invalidates only its keys', async () => {
  let cancel = { status: 202, body: { data: runView('r1', { cancel_requested_at: new Date().toISOString() }) } }
  let readAll = { body: { data: { marked: 1, run_ids: ['r1'] } } }
  const reply = (method, path) => {
    if (path.endsWith('/dry-run')) return { body: dryRun({ targets: dryTargets(1, 1), queued: null }) }
    if (path === '/runs/r1/cancel') return cancel
    if (path === '/notifications/n1/read') return { body: { data: { id: 'n1', read: true, run_id: 'r1' } } }
    if (path === '/notifications/n2/read') return { body: { data: { id: 'n2', read: true, run_id: null } } }
    if (path === '/notifications/read-all') return readAll
    if (path === '/resources/articles/actions/publish' && method === 'POST') return { status: 202, body: { status: 'queued', run_id: 'r3', queued_at: new Date().toISOString() } }
    if (path.startsWith('/runs/')) return { body: { data: runView(path.split('/')[2]), actors: NO_ACTORS } }
    if (path.startsWith('/runs')) return { body: runsPage([]) }
    if (path === '/inbox') return { body: inbox() }
    return incidental(method, path)
  }
  const app = await mount('/', m10Manifest(), reply)
  const post = (path, body = {}) => (cache) => cache.request('POST', path, body)

  const dry = await rereads(app, post('/resources/articles/actions/publish/dry-run', { target_ids: ['1'], input: {} }))
  assert.deepEqual(dry, { gets: [], written: 0 }, 'a dry run is a read')

  const cancelled = await rereads(app, post('/runs/r1/cancel'))
  assert.deepEqual(cancelled, { gets: ['/inbox', '/runs/r1', '/runs?status=active'], written: 0 })
  cancel = { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
  assert.deepEqual(await rereads(app, post('/runs/r1/cancel')), { gets: ['/runs/r1'], written: 0 }, 'a cancel\'s 403 re-reads only that run')
  cancel = { status: 409, body: { error: { code: 'conflict', message: 'Finished.' } } }
  assert.deepEqual(await rereads(app, post('/runs/r1/cancel')), { gets: ['/runs/r1'], written: 0 }, 'and so does its 409')

  assert.deepEqual(await rereads(app, post('/notifications/n1/read')), { gets: ['/inbox', '/notifications?limit=20', '/runs/r1'], written: 0 }, 'marking a run\'s notice read re-reads that run')
  assert.deepEqual(await rereads(app, post('/notifications/n2/read')), { gets: ['/inbox', '/notifications?limit=20'], written: 0 })
  assert.deepEqual(await rereads(app, post('/notifications/read-all')), { gets: ['/inbox', '/notifications?limit=20', '/runs/r1'], written: 0 }, 'read-all re-reads the runs it marked')
  readAll = { body: { data: { marked: 3, run_ids: [] } } }
  assert.deepEqual(await rereads(app, post('/notifications/read-all')), { gets: ['/inbox', '/notifications?limit=20', '/runs/r1', '/runs/r2'], written: 0 }, 'and every run page when it names none')

  const queued = await rereads(app, post('/resources/articles/actions/publish', { target_ids: ['1'], input: {} }))
  assert.deepEqual(queued, { gets: ['/inbox', '/runs?status=active'], written: 0 }, 'a queued 202 re-reads the runs lists and the inbox only')
})
const queuedManifest = () => {
  const schema = m10Manifest()
  schema.resources[0].actions[0].queued = { timeout_seconds: 900 }
  return schema
}

test('the header\'s run indicator renders in the first frame with the same box, and links to the active runs', async () => {
  const first = []
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/inbox' ? { body: inbox({ runs_active: 3 }), delay: 150 } : incidental(method, path)), {
    settle: 0,
    before: (window) => {
      new window.MutationObserver(() => {
        const slot = window.document.querySelector('[data-header-slot="runs"]')
        if (slot && !first.length) first.push(slot.className, slot.firstElementChild?.className)
      }).observe(window.document, { subtree: true, childList: true })
    },
  })
  await mainReady(app)
  assert.ok(first.length, 'the indicator is in the first frame')
  await waitFor(() => /3/.test(app.$('[data-header-slot="runs"]')?.textContent ?? ''))
  const slot = app.$('[data-header-slot="runs"]')
  assert.deepEqual([slot.className, slot.firstElementChild?.className], first, 'the same box after the count lands')
  assert.match(slot.className, /size-8/)
  const badge = slot.querySelector('[data-count]')
  assert.equal(badge.textContent, '3')
  assert.match(badge.className, /absolute/, 'the count is an absolutely positioned badge')
  assert.equal(slot.querySelector('a').getAttribute('href'), '/admin/runs?status=active')
})

test('/inbox replaces the approvals poll without a second timer', async () => {
  const intervals = []
  // The bundle's timers are the process's own (jsdom's window isn't the global for them).
  const original = globalThis.setInterval
  globalThis.setInterval = (fn, ms, ...rest) => {
    intervals.push(ms)
    return original(fn, ms, ...rest)
  }
  let app
  try {
    app = await mount('/', m10Manifest(), (method, path) => (path === '/inbox' ? { body: inbox({ approvals_waiting: 4, runs_active: 1 }) } : incidental(method, path)))
  } finally {
    globalThis.setInterval = original
  }
  assert.equal(app.calls.filter((call) => call.path === '/inbox').length, 1)
  assert.equal(app.calls.filter((call) => call.path === '/approvals/waiting').length, 0)
  assert.deepEqual(intervals.filter((ms) => ms === 60_000), [60_000], 'one minute timer for every header count')
  assert.match(app.$$('nav a').find((anchor) => anchor.textContent.includes('Approvals')).textContent, /4/)
  assert.match(app.$('[data-header-slot="runs"]').textContent, /1/)
})

test('a queued submit closes with a toast linking the run; the finished run toasts once and refreshes its resource once', async () => {
  let status = 'running'
  const app = await mount('/resources/articles', queuedManifest(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/publish') return { status: 202, body: { status: 'queued', run_id: 'r9', queued_at: new Date().toISOString() } }
    if (path === '/runs/r9') return { body: { data: runView('r9', { status, finished_at: status === 'running' ? null : new Date().toISOString(), progress: { total: 2, done: status === 'running' ? 1 : 2, failed: 0, skipped: 0 } }), actors: NO_ACTORS } }
    if (path === '/inbox') return { body: inbox() }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Publish'))
  assert.match(app.$('[role=dialog]').textContent, /Runs in the background/)
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Publish'))
  assert.ok(app.$('[role=dialog]') === null, 'the modal closed')
  assert.ok(toastTexts(app).some((text) => /Publish queued/.test(text) && /View run/.test(text)), toastTexts(app).join('|'))
  const listReads = () => app.calls.filter((call) => call.method === 'GET' && isRows(call.path)).length
  const lists = listReads()
  await sleep(2300)
  assert.equal(listReads(), lists, 'nothing refreshed while it runs')
  status = 'succeeded'
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Publish: succeeded/.test(text))), 'the finish toast')
  await sleep(2500)
  assert.equal(toastTexts(app).filter((text) => /Publish: succeeded/.test(text)).length, 1, 'one toast')
  assert.equal(listReads() - lists, 1, 'one refresh of the resource')
  const view = app.$$('[role=status] button').find((button) => button.textContent === 'View run')
  await app.click(view)
  assert.equal(app.dom.window.location.pathname, '/admin/runs/r9')
})

test('the run page shows progress, people, failures, the target query, and cancels through its own write', async () => {
  let cancelled = false
  const run = () => runView('r1', {
    approved_by: 'user:2', approval_id: 'a1', note: 'Fetched page 3 of 9', progress: { total: 40, done: 12, failed: 1, skipped: 2 },
    outcomes: { failed: [{ id: '7', reason: 'Timed out.' }], skipped: [] }, target_query: { q: 'mug', filters: { status: { eq: 'draft' } } },
    cancel_requested_at: cancelled ? new Date().toISOString() : null, can_cancel: !cancelled,
  })
  const app = await mount('/runs/r1', m10Manifest(), (method, path) => {
    if (method === 'POST' && path === '/runs/r1/cancel') {
      cancelled = true
      return { status: 202, body: { data: run() } }
    }
    if (path === '/runs/r1') return { body: { data: run(), actors: { human: { 'user:1': 'Ada Admin', 'user:2': 'Bob' }, agent: {}, service: {} } } }
    return { body: inbox() }
  })
  const text = app.$('main').textContent
  for (const part of [/Publish/, /Running/, /12 of 40/, /1 failed/, /2 skipped/, /Fetched page 3 of 9/, /Ada Admin/, /Bob/, /search “mug”, status is Draft/, /Timed out\./]) assert.match(text, part)
  assert.equal(app.$('main a[href="/admin/resources/articles/records/7"]')?.textContent.includes('7'), true, 'a failed target links its record')
  assert.ok(app.$('[role=progressbar]'), 'a progress bar')
  await app.click(app.button('Cancel run'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel run'))
  await sleep(150)
  assert.deepEqual(app.writes().map((call) => call.path), ['/runs/r1/cancel'])
  assert.equal(app.button('Cancel run'), undefined, 'no second cancel')
})

test('a run that ended stale because its action changed says so in its title', async () => {
  const run = runView('r48', { status: 'stale', error: { code: 'contract_changed', message: 'What this action does changed since it was requested; request it again.', key: 'run.error.contract_changed', params: {} } })
  const app = await mount('/runs/r48', m10Manifest(), (method, path) => (path === '/runs/r48' ? { body: { data: run, actors: NO_ACTORS } } : { body: inbox() }))
  const alert = app.$('main [role=alert]')
  assert.ok(alert, 'an alert')
  assert.match(alert.textContent, /Action changed/)
  assert.match(alert.textContent, /What this action does changed since it was requested; request it again\./)
})

test('the run page polls while live, marks its notice read once, and a 404 ends it without another request', async () => {
  // A run id of its own: earlier tests' pages may still poll theirs through this test's fetch.
  let polls = 0
  let gone = false
  const app = await mount('/runs/r33', m10Manifest(), (method, path) => {
    if (path === '/runs/r33') {
      polls++
      return gone ? notFound : { body: { data: runView('r33', { notification_id: 'n1' }), actors: NO_ACTORS } }
    }
    if (method === 'POST') return { body: { data: { id: 'n1', read: true, run_id: 'r33' } } }
    return { body: inbox() }
  })
  await sleep(2600)
  assert.ok(polls >= 2, `polled ${polls}`)
  assert.deepEqual(app.writes().map((call) => call.path), ['/notifications/n1/read'], 'its notice marked read once')
  gone = true
  await waitFor(() => /not found/i.test(app.$('main').textContent), 3000)
  const after = polls
  await sleep(2500)
  assert.equal(polls, after, 'no request after the 404')
})

test('a finished run shows its result to its requester, or says why not', async () => {
  const view = { data: { kind: 'key_value', entries: [{ label: 'Short', value: 3, format: null, tone: null }] }, records: {} }
  const shown = await mount('/runs/r1', m10Manifest(), (_, path) =>
    path === '/runs/r1' ? { body: { data: runView('r1', { status: 'succeeded', result: { message: 'Published 40 articles.', tone: 'positive', view } }), actors: NO_ACTORS } } : { body: inbox() })
  assert.match(shown.$('main').textContent, /Published 40 articles\./)
  const area = shown.$('[data-result-view]')
  assert.match(area.className, /max-h-\[60vh\]/, 'the view sits in a bounded area')
  assert.match(area.textContent, /Short/)
  const withheld = await mount('/runs/r1', m10Manifest(), (_, path) =>
    path === '/runs/r1' ? { body: { data: runView('r1', { status: 'succeeded', result: null, result_withheld: true }), actors: NO_ACTORS } } : { body: inbox() })
  assert.match(withheld.$('main').textContent, /The result is only shown to its requester while they can run this action\./)
})

test('the runs list pages, filters by status, and offers the scope toggle to human admins', async () => {
  const app = await mount('/runs', m10Manifest(), (_, path) =>
    path.startsWith('/runs') ? { body: runsPage([runView('r1'), runView('r2', { status: 'failed', action_label: 'Purge' })], { has_more: true }) } : { body: inbox() })
  assert.match(app.$('main').textContent, /Publish/)
  assert.match(app.$('main').textContent, /Purge/)
  assert.ok(app.$('main a[href="/admin/runs/r1"]'), 'rows open their run')
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Active'))
  assert.ok(app.calls.some((call) => call.path === '/runs?status=active'), app.calls.map((call) => call.path).join(','))
  await app.click(app.$$('[role=tab]').find((tab) => tab.textContent === 'Everyone'))
  assert.ok(app.calls.some((call) => call.path === '/runs?scope=visible&status=active'), app.calls.map((call) => call.path).join(','))
  const agent = await mount('/runs', m10Manifest({ actor: { kind: 'agent', is_admin: true } }), (_, path) => (path.startsWith('/runs') ? { body: runsPage([]) } : { body: inbox() }))
  assert.ok(agent.$$('[role=tab]').find((tab) => tab.textContent === 'Everyone') === undefined)
})

test('a previewing action dry-runs its exact input before it can run, and shows the changes', async () => {
  const schema = withAction(m10Manifest(), actionEntry({
    name: 'discount', label: 'Discount', side_effect: 'mutating', target: 'records', placement: ['row'], preview: true,
    input_schema: { type: 'object', properties: { percent: { type: 'integer', title: 'Percent' } }, required: ['percent'] },
  }))
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/dry-run')) return { body: dryRun({ targets: dryTargets(1, 1), queued: null, changes: [{ id: '1', fields: { price: { before: '24.90', after: '19.90' } } }] }) }
    if (method === 'POST') return { body: completed({ message: 'Discounted.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature', 'discount']) } }
  })
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Discount'))
  assert.equal(app.writes().length, 0, 'nothing is sent before the input is filled')
  await app.type(app.fieldInput('Percent'), '20')
  await app.click(dialogButton(app, 'Review'))
  assert.deepEqual(app.writes().map((call) => [call.path, call.body]), [['/resources/articles/actions/discount/dry-run', { target_ids: ['1'], input: { percent: 20 } }]])
  assert.match(app.$('[data-dry-run]').textContent, /price/i)
  assert.match(app.$('[data-dry-run]').textContent, /24\.90 → 19\.90/)
  await app.click(dialogButton(app, 'Run discount'))
  assert.deepEqual(app.writes().at(-1).body, { target_ids: ['1'], input: { percent: 20 } })
  assert.ok(app.$('[role=dialog]') === null)
})

test('a previewing reveals action reviews without a key, then runs with one', async () => {
  const schema = withAction(m10Manifest(), actionEntry({ name: 'rotate', label: 'Rotate key', side_effect: 'destructive', target: 'records', placement: ['row'], reveals: true, preview: true }))
  const app = await mount('/resources/articles', schema, (method, path, body) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/dry-run')) return { body: dryRun({ targets: dryTargets(1, 1), queued: null }) }
    if (method === 'POST') {
      return body.idempotency_key
        ? { body: completed({ message: 'Key rotated.', reveal: { label: 'Portal API key', value: 'sk-SECRET-9' } }) }
        : { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { idempotency_key: ['This action shows a secret once; send an idempotency_key.'] } } } }
    }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature', 'rotate']) } }
  }, { before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async () => undefined }, configurable: true }) })
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Rotate key'))
  assert.deepEqual(app.writes().map((call) => [call.path, call.body]), [['/resources/articles/actions/rotate/dry-run', { target_ids: ['1'], input: {} }]], 'the mandatory review needs no idempotency_key, so it sends none')
  assert.ok(app.$('[data-dry-run] [role=alert]') === null, 'the review is not refused')
  assert.match(app.$('[data-dry-run]').textContent, /1 match · 1 will run/)
  assert.equal(dialogButton(app, 'Rotate key').disabled, false)
  await app.click(dialogButton(app, 'Rotate key'))
  const run = app.writes().at(-1)
  assert.equal(run.path, '/resources/articles/actions/rotate')
  assert.equal(typeof run.body.idempotency_key, 'string', 'the run itself carries the key minted for this opening')
  assert.match(app.$('[role=dialog]').textContent, /sk-SECRET-9/)
})

test('an approved request shows its run, and a withheld result says why', async () => {
  const approval = m11Approval('a1', { status: 'approved', decided_at: new Date().toISOString(), decision: { can_decide: false, reason: null }, run: { id: 'r1', status: 'running', progress: { total: 10, done: 4, failed: 0, skipped: 0 } }, result_withheld: true })
  const app = await mount('/approvals/a1?view=history', m11Schema(), (_, path) =>
    path === '/approvals/a1' ? { body: { data: approval, actors: NO_ACTORS } } : path === '/inbox' ? { body: inbox() } : { body: { data: [approval], actors: NO_ACTORS } })
  const pane = app.$('[aria-label=Request]')
  assert.match(pane.textContent, /Approved/)
  const link = pane.querySelector('a[href="/admin/runs/r1"]')
  assert.ok(link, 'the run sidecar links its run')
  assert.match(link.textContent, /4 of 10/)
  assert.match(pane.textContent, /The result is only shown to its requester while they can run this action\./)
})

test('the bell lists the newest notices in a fixed-height list, pages back, marks read, and follows a run notice', async () => {
  const newest = Array.from({ length: 20 }, (_, index) => notice(`n${index + 1}`, index === 0 ? { run_id: 'r1', title: 'Rescrape: succeeded' } : { read: index > 2 }))
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 3 }) }
    if (path === '/notifications?limit=20') return { body: { data: newest, has_more: true, actors: NO_ACTORS }, delay: 600 }
    if (path === '/notifications?before=n20&limit=20') return { body: { data: [notice('n21', { read: true })], has_more: false, actors: NO_ACTORS } }
    if (method === 'POST' && path === '/notifications/read-all') return { body: { data: { marked: 3, run_ids: ['r1'] } } }
    if (method === 'POST') return { body: { data: { id: 'n1', read: true, run_id: 'r1' } } }
    if (path === '/runs/r1') return { body: { data: runView('r1', { status: 'succeeded' }), actors: NO_ACTORS } }
    return incidental(method, path)
  })
  await waitFor(() => /3/.test(app.$('[data-header-slot="bell"]')?.textContent ?? ''))
  await app.click(app.$('[data-header-slot="bell"] button'))
  const list = app.$('[data-notices]')
  assert.match(list.className, /\bh-80\b/, 'the list has its final height while it loads')
  await sleep(120)
  assert.equal(list.querySelector('[data-pending]')?.getAttribute('data-pending'), 'shown', 'skeleton rows through Pending')
  await waitFor(() => app.$$('[data-notice]').length === 20)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/notifications')).length, 1, 'the newest 20, once')
  await app.click(app.$$('[data-header-slot="bell"] button').find((button) => button.textContent === 'Older'))
  await waitFor(() => app.$$('[data-notice]').length === 21)
  assert.ok(!app.$$('[data-header-slot="bell"] button').some((button) => button.textContent === 'Older'), 'no more pages')

  const before = app.calls.length
  await app.click(app.$$('[data-header-slot="bell"] button').find((button) => button.textContent === 'Mark all read'))
  await sleep(80)
  assert.deepEqual(app.writes().map((call) => call.path), ['/notifications/read-all'])
  assert.ok(!app.calls.slice(before).some((call) => call.path === '/schema' || call.path.startsWith('/resources')), 'never afterWrite(null)')

  await app.click(app.$('[data-notice="n1"]'))
  await sleep(80)
  assert.deepEqual(app.writes().map((call) => call.path), ['/notifications/read-all', '/notifications/n1/read'], 'opening an unread notice marks it read')
  assert.equal(app.dom.window.location.pathname, '/admin/runs/r1', 'a run notice opens its run')
  assert.ok(app.$('[data-notices]') === null, 'the popover closed')
})

// A request notice opens the Waiting view (its link); a decision notice opens its approval.
test('the bell sends a request notice to the Waiting view and a decision notice to its approval', async () => {
  const waiting = { href: '/admin/approvals', external: false, spa: '/approvals' }
  const notices = [
    notice('q1', { title: 'Publish on Articles is waiting for approval', link: waiting }),
    notice('d1', { title: 'Publish on Articles was rejected', approval_id: 'ap 1' }),
  ]
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 2 }) }
    if (path === '/notifications?limit=20') return { body: { data: notices, has_more: false, actors: NO_ACTORS } }
    if (method === 'POST') return { body: { data: { id: path.split('/')[2], read: true, run_id: null } } }
    return incidental(method, path)
  })
  const open = async (id) => {
    await waitFor(() => /2/.test(app.$('[data-header-slot="bell"]')?.textContent ?? ''))
    await app.click(app.$('[data-header-slot="bell"] button'))
    await waitFor(() => app.$$('[data-notice]').length === 2)
    if (id === 'd1') assert.match(app.$('[data-notice="d1"]').textContent, /View request/, 'the decision notice says where it leads')
    if (id === 'q1') assert.match(app.$('[data-notice="q1"]').textContent, /View waiting requests/, 'so does the request notice')
    await app.click(app.$(`[data-notice="${id}"]`))
    await sleep(60)
  }
  await open('q1')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals', 'a request notice opens the Waiting view')
  await open('d1')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/ap%201', 'a decision notice opens its approval')
})

// Notices and their actors.
test('a notice from a sender shows its actor chip in a fixed-height row', async () => {
  const actors = { human: {}, agent: { 'agent:9': 'moderator' }, service: {} }
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 1 }) }
    if (path === '/notifications?limit=20') return { body: { data: [notice('n1', { sender: { kind: 'agent', id: 'agent:9' } }), notice('n2')], has_more: false, actors } }
    return incidental(method, path)
  })
  await app.click(app.$('[data-header-slot="bell"] button'))
  await waitFor(() => app.$$('[data-notice]').length === 2)
  const [sent, plain] = app.$$('[data-notice]')
  assert.match(sent.textContent, /moderator\s*bot/, 'the sender by name, labelled as a bot')
  assert.ok(sent.querySelector('[data-kind=agent]'), 'the sender\'s avatar')
  assert.ok(plain.querySelector('[data-kind]') === null, 'no chip without a sender')
  assert.deepEqual([sent.className, plain.className].map((name) => /\bh-16\b/.test(name)), [true, true], 'the same fixed row height')
})

test('a notice opens a new tab only for an external link; other links stay in this tab', async () => {
  const opened = []
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 3 }) }
    if (path === '/notifications?limit=20') {
      return { body: { data: [
        notice('n1', { link: { href: '/shop/orders/7', external: false, spa: null } }),
        notice('n2', { link: { href: 'https://pay.example.com/r/1', external: true, spa: null } }),
        notice('n3', { link: { href: '/admin/resources/articles/records/1', external: false, spa: '/resources/articles/records/1' }, target: { resource: 'articles', id: '1' } }),
      ], has_more: false, actors: NO_ACTORS } }
    }
    if (method === 'POST') return { body: { data: { id: 'n', read: true, run_id: null } } }
    return incidental(method, path)
  }, { before: (window) => { window.open = (...args) => opened.push(args) } })
  const follow = async (id) => {
    await app.click(app.$('[data-header-slot="bell"] button'))
    await waitFor(() => app.$(`[data-notice="${id}"]`))
    await app.click(app.$(`[data-notice="${id}"]`))
  }
  await follow('n1')
  assert.deepEqual(opened, [], 'a link on this site opens in the same tab')
  await follow('n2')
  assert.deepEqual(opened.map((args) => args.slice(0, 2)), [['https://pay.example.com/r/1', '_blank']], 'an external link opens a new tab')
  await follow('n3')
  assert.equal(opened.length, 1)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1', 'an in-app link goes through the router')
})

test('a notice followed in this tab is marked read by a request that outlives the page', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/inbox') return { body: inbox({ notifications_unread: 1 }) }
    if (path === '/notifications?limit=20') return { body: { data: [notice('n1', { link: { href: '/shop/orders/7', external: false, spa: null } })], has_more: false, actors: NO_ACTORS } }
    if (method === 'POST') return { body: { data: { id: 'n1', read: true, run_id: null } } }
    return incidental(method, path)
  })
  await app.click(app.$('[data-header-slot="bell"] button'))
  await waitFor(() => app.$('[data-notice="n1"]'))
  await app.click(app.$('[data-notice="n1"]'))
  assert.deepEqual(app.writes().map((call) => call.path), ['/notifications/n1/read'])
  assert.deepEqual(app.keepalives, ['POST /notifications/n1/read'], 'the mark-read survives the same-tab navigation that follows it')
})

test('an approval counts its targets by target_count and says its target query in words', async () => {
  const many = m11Approval('a1', { target_ids: ['1', '2'], target_ids_truncated: true, target_count: 250, diff_preview: null, target_query: { q: 'mug', filters: { status: { eq: 'draft' } } } })
  const hidden = m11Approval('a2', { target_ids: [], target_count: 40, diff_preview: null, target_query: null, target_query_hidden: true })
  const app = await mount('/approvals/a1', m11Schema(), (_, path) => {
    if (path === '/approvals/a1') return { body: { data: many, actors: NO_ACTORS } }
    if (path === '/approvals/a2') return { body: { data: hidden, actors: NO_ACTORS } }
    if (path === '/inbox') return { body: inbox() }
    return { body: { data: [many, hidden], actors: NO_ACTORS } }
  })
  const [first, second] = app.$$('[aria-label=Requests] li')
  assert.match(first.textContent, /Publish · 250 articles/)
  assert.match(second.textContent, /Publish · 40 articles/)
  const pane = app.$('[aria-label=Request]')
  assert.match(pane.textContent, /250 matching search “mug”, status is Draft/)
  await app.click(second.querySelector('button'))
  assert.match(app.$('[aria-label=Request]').textContent, /40 matching a list query you can't see/)
})

test('an executed approval shows its whole stored result: view, download, visit and open', async () => {
  const view = { data: { kind: 'key_value', entries: [{ label: 'Short', value: 3, format: null, tone: null }] }, records: {} }
  const done = m11Approval('h1', {
    status: 'executed', decision_kind: 'approved', decided_by_id: 'user:2', decision: { can_decide: false, reason: null },
    result: { message: 'Published 3 articles.', tone: 'positive', view, download: { name: 'report.csv', url: '/files/report.csv' }, visit: { resource: 'articles', id: '7' }, open: null },
  })
  const app = await mount('/approvals/h1', m11Schema(), (_, path) => ({ body: path === '/approvals/h1' ? { data: done, actors: NO_ACTORS } : path === '/inbox' ? inbox() : { data: [done], actors: NO_ACTORS } }))
  const pane = app.$('[aria-label=Request]')
  assert.match(pane.textContent, /Published 3 articles\./)
  assert.match(pane.querySelector('[data-result-view]')?.textContent ?? '', /Short/, 'the structured view')
  assert.ok([...pane.querySelectorAll('a')].some((anchor) => anchor.textContent.includes('Download report.csv')), 'the download')
  assert.ok(pane.querySelector('a[href="/admin/resources/articles/records/7"]'), 'the visited record')
  const unavailable = m11Approval('h2', { status: 'executed', decision_kind: 'approved', decision: { can_decide: false, reason: null }, result: { message: null, view: null, view_unavailable: true } })
  const other = await mount('/approvals/h2', m11Schema(), (_, path) => ({ body: path === '/approvals/h2' ? { data: unavailable, actors: NO_ACTORS } : path === '/inbox' ? inbox() : { data: [unavailable], actors: NO_ACTORS } }))
  assert.match(other.$('[aria-label=Request]').textContent, /This result can't be displayed\./)
})

test('History without an id reads the first row in full when it is executed or withheld', async () => {
  const listed = m11Approval('h1', { status: 'executed', decision_kind: 'approved', decision: { can_decide: false, reason: null }, result: null })
  const full = { ...listed, result: { message: 'Published 3 articles.', tone: 'positive' } }
  const app = await mount('/approvals?view=history', m11Schema(), (_, path) => {
    if (path === '/approvals/h1') return { body: { data: full, actors: NO_ACTORS } }
    if (path === '/inbox') return { body: inbox() }
    return { body: { data: [listed], actors: NO_ACTORS } }
  })
  await waitFor(() => /Published 3 articles\./.test(app.$('[aria-label=Request]')?.textContent ?? ''), 1000)
  assert.ok(app.calls.some((call) => call.path === '/approvals/h1'), 'the first row is read in full')
  assert.match(app.$('[aria-label=Request]').textContent, /Published 3 articles\./)
  assert.equal(app.dom.window.location.pathname, '/admin/approvals', 'the URL stays on the list')

  const rejected = m11Approval('h2', { status: 'rejected', decision_kind: 'rejected', decision: { can_decide: false, reason: null } })
  const plain = await mount('/approvals?view=history', m11Schema(), (_, path) => (path === '/inbox' ? { body: inbox() } : { body: { data: [rejected], actors: NO_ACTORS } }))
  assert.ok(!plain.calls.some((call) => call.path.startsWith('/approvals/')), 'a rejected first row needs no second read')
})

test('a run that finished before its cancel took effect says so', async () => {
  const app = await mount('/runs/r41', m10Manifest(), (_, path) =>
    path === '/runs/r41' ? { body: { data: runView('r41', { status: 'succeeded', cancel_requested_at: new Date().toISOString(), can_cancel: false, finished_at: new Date().toISOString() }), actors: NO_ACTORS } } : { body: inbox() })
  assert.match(app.$('main').textContent, /Finished before it could stop\./)
})

test('the run page\'s second placeholder card has the six rows of the loaded card', async () => {
  const app = await mount('/runs/r42', m10Manifest(), (_, path) =>
    path === '/runs/r42' ? { body: { data: runView('r42', { status: 'succeeded', finished_at: new Date().toISOString() }), actors: NO_ACTORS }, delay: 300 } : { body: inbox() }, { settle: 0 })
  await mainReady(app)
  await waitFor(() => app.$('[aria-label="Loading the run"]'), 1000)
  const placeholder = app.$('[aria-label="Loading the run"]').children[1]
  const rows = [...placeholder.children]
  await waitFor(() => app.$('main dl'), 1000)
  const loaded = [...app.$('main dl').children]
  assert.equal(loaded.length, 6)
  assert.deepEqual(rows.map((row) => /\bh-7\b/.test(row.className)), loaded.map((row) => /\bh-7\b/.test(row.className)), 'six rows of the same height')
})

test('a cancel of a run whose id needs encoding re-reads that run', async () => {
  const id = 'r:43'
  let cancelled = false
  const app = await mount(`/runs/${encodeURIComponent(id)}`, m10Manifest(), (method, path) => {
    if (method === 'POST' && path === `/runs/${encodeURIComponent(id)}/cancel`) {
      cancelled = true
      return { status: 202, body: { data: runView(id, { cancel_requested_at: new Date().toISOString(), can_cancel: false }) } }
    }
    if (path === `/runs/${encodeURIComponent(id)}`) return { body: { data: runView(id, cancelled ? { cancel_requested_at: new Date().toISOString(), can_cancel: false } : {}), actors: NO_ACTORS } }
    return { body: inbox() }
  })
  // Polls wait while the tab is hidden: only the cancel's own re-read can read the run again.
  Object.defineProperty(app.dom.window.document, 'hidden', { value: true, configurable: true })
  await app.click(app.button('Cancel run'))
  const reads = () => app.calls.filter((call) => call.method === 'GET' && call.path === `/runs/${encodeURIComponent(id)}`).length
  const before = reads()
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel run'))
  assert.deepEqual(app.writes().map((call) => call.path), [`/runs/${encodeURIComponent(id)}/cancel`])
  assert.equal(reads(), before + 1, 'the cancel re-reads its run once')
})

test('stacked toasts move by transform only: a toast arriving or leaving shifts no other box', async () => {
  const refused = { status: 409, body: { error: { code: 'conflict', message: 'The run already ended.' } } }
  const app = await mount('/runs/r44', m10Manifest(), (method, path) => {
    if (method === 'POST' && path === '/runs/r44/cancel') return refused
    if (path === '/runs/r44') return { body: { data: runView('r44'), actors: NO_ACTORS } }
    return { body: inbox() }
  })
  for (let attempt = 0; attempt < 2; attempt++) {
    await app.click(app.button('Cancel run'))
    await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel run'))
  }
  const toasts = app.$$('[role=status], [role=alert]').filter((toast) => /Couldn't cancel/.test(toast.textContent))
  assert.equal(toasts.length, 2)
  const region = toasts[0].closest('[aria-live]')
  assert.doesNotMatch(region.className, /flex-col/, 'the region stacks nothing in flow, so its box never changes')
  for (const toast of toasts) {
    const slot = toast.parentElement
    assert.match(slot.className, /\babsolute\b/, 'each toast sits in its own positioned slot')
    assert.match(slot.style.transform, /translateY/, 'and is lifted by a transform')
  }
})

test('attach and detach events read as sentences with the visible titles, and a hidden one as the placeholder', async () => {
  const schema = m11Schema()
  schema.resources[0].fields.push({ ...field('tags', keysSchema, { ...manyHints('field', { target: 'tags' }) }), title: 'Tags' })
  const rows = [
    auditRow({ id: 'r1', event: 'relation.attached', before: null, after: { relation: 'tags', ids: [3, 7], titles: { 3: 'Mugs', 7: 'Cups' } } }),
    auditRow({ id: 'r2', event: 'relation.detached', before: null, after: { relation: 'tags', ids: [9], titles: {} } }),
    auditRow({ id: 'r3', event: 'relation.attached', before: null, after: { redacted: "Changed related items you can't see" } }),
  ]
  const app = await mount('/audit', schema, (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 3, actors: m11Names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /moderator attached Mugs, Cups to Tags on Hello, backroom/)
  assert.match(lines[1], /moderator detached 9 from Tags on Hello, backroom/)
  assert.match(lines[2], /moderator · Changed related items you can't see on Hello, backroom/)
})

test('a gated many field is read-only chips with the approval hint', async () => {
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path === '/resources/articles/records/1') return m16Record({ tags: [3, 7] }, { labels: { tags: { 3: 'rust', 7: 'go' } }, relations: { tags: { can_edit: false, can_attach: true, can_detach: true, approval: { by: ['admin'], ttl_seconds: 3600 } } } })
    return incidental(method, path)
  })
  await sleep(300)
  const box = app.$('[data-field=tags]')
  assert.deepEqual(tagChips(app).map((chip) => chip.textContent), ['rust', 'go'])
  assert.ok(box.querySelector('input, select, button') === null, 'no picker and no remove buttons')
  assert.match(box.textContent, /need approval/)
  assert.equal(app.calls.some((call) => call.path.startsWith('/resources/articles/options?field=tags')), false, 'no options read')
})

// --- Relation regressions ------------------------------------------------------------------------

test('a pending @detach.categories request names its relation and lists its keys by title or #id; a redacted one says so', async () => {
  const schema = m16WriteManifest()
  schema.resources.find((resource) => resource.slug === 'products').fields.push({ ...field('categories', keysSchema, manyHints('tab', { target: 'categories' })), title: 'Categories' })
  // As the demo seeds it: pricing-bot's detach of the tote from Travel, waiting for an admin.
  const request = (id, action, label, relations) => m11Approval(id, {
    resource_slug: 'products', action_name: action, action_label: label, target_ids: ['4'], target_count: 1, input: {},
    diff_preview: { targets: [{ id: 4, name: 'Canvas tote' }], relations: { categories: relations } },
  })
  const seeded = request('r1', '@detach.categories', 'Detach categories', { attach: [], detach: [{ id: 2, title: 'Travel' }, { id: 6 }] })
  const hidden = request('r2', '@attach.categories', 'Attach categories', { attach: [], detach: [], redacted: true })
  const app = await mount('/approvals/r1', schema, (_, path) => {
    if (path === '/approvals/r1') return { body: { data: seeded, actors: m11Names } }
    if (path === '/approvals/r2') return { body: { data: hidden, actors: m11Names } }
    if (path === '/inbox') return { body: inbox() }
    return { body: { data: [seeded, hidden], page: 1, per_page: 25, has_more: false, actors: m11Names } }
  })
  const [first, second] = app.$$('[aria-label=Requests] li')
  assert.match(first.textContent, /Detach categories · Canvas tote/)
  assert.match(second.textContent, /Attach categories · Canvas tote/)
  const change = [...app.$('[aria-label=Request]').querySelectorAll('section')].find((section) => /What will change/.test(section.textContent))
  assert.ok(change, 'the relation change is shown')
  assert.match(change.textContent, /Detach from Categories/)
  assert.deepEqual([...change.querySelectorAll('[data-chip]')].map((chip) => chip.textContent), ['Travel', '#6'], 'each key by its title, else #id')
  assert.doesNotMatch(change.textContent, /Attach to/, 'an empty side is left out')
  await app.click(second.querySelector('button'))
  const redacted = app.$('[aria-label=Request]')
  assert.match(redacted.textContent, /Changed related items you can't see/)
  assert.equal(redacted.querySelectorAll('[data-chip]').length, 0, 'no keys and no count')
})

test('a refused relation built-in reads with its relation; without one, the placeholder', async () => {
  const schema = m11Schema()
  schema.resources[0].fields.push({ ...field('tags', keysSchema, { ...manyHints('field', { target: 'tags' }) }), title: 'Tags' })
  const denied = { event: 'relation.detached', outcome: 'denied', action_name: '@detach.tags', before: null }
  const rows = [
    auditRow({ id: 'd1', ...denied, after: { relation: 'tags' } }),
    auditRow({ id: 'd2', ...denied, after: { redacted: "Changed related items you can't see" } }),
  ]
  const app = await mount('/audit', schema, (method, path) => (path.startsWith('/audit') ? { body: { data: rows, page: 1, per_page: 50, total: 2, actors: m11Names } } : incidental(method, path)))
  const lines = app.$$('main section li').map((line) => line.textContent)
  assert.match(lines[0], /moderator was refused detaching from Tags on Hello, backroom/)
  assert.match(lines[1], /moderator · Changed related items you can't see on Hello, backroom/)
})

test('a redacted or empty relation change is a card <div>, not a <p> inside a <dl>', async () => {
  const schema = m16WriteManifest()
  schema.resources.find((resource) => resource.slug === 'products').fields.push({ ...field('categories', keysSchema, manyHints('tab', { target: 'categories' })), title: 'Categories' })
  const request = (id, relations) => m11Approval(id, {
    resource_slug: 'products', action_name: '@attach.categories', action_label: 'Attach categories', target_ids: ['4'], target_count: 1, input: {},
    diff_preview: { targets: [{ id: 4, name: 'Canvas tote' }], relations: { categories: relations } },
  })
  const redacted = request('r1', { attach: [], detach: [], redacted: true })
  const empty = request('r2', { attach: [], detach: [] })
  const app = await mount('/approvals/r1', schema, (_, path) => {
    if (path === '/approvals/r1') return { body: { data: redacted, actors: m11Names } }
    if (path === '/approvals/r2') return { body: { data: empty, actors: m11Names } }
    if (path === '/inbox') return { body: inbox() }
    return { body: { data: [redacted, empty], page: 1, per_page: 25, has_more: false, actors: m11Names } }
  })
  for (const index of [0, 1]) {
    await app.click(app.$$('[aria-label=Requests] li')[index].querySelector('button'))
    const change = [...app.$('[aria-label=Request]').querySelectorAll('section')].find((section) => /What will change/.test(section.textContent))
    assert.ok(change, `request ${index + 1}: the relation change is shown`)
    assert.ok(change.querySelector('dl')?.outerHTML ?? null === null, `request ${index + 1}: no definition list without keys`)
    const note = [...change.querySelectorAll('p')].find((line) => /Changed related items you can't see/.test(line.textContent))
    assert.ok(note, `request ${index + 1}: the note`)
    assert.equal(note.parentElement.tagName, 'DIV', `request ${index + 1}: the note's card is a div`)
    assert.match(note.parentElement.className, /rounded-md border/)
  }
})

// The backtick scan is one pass. 300 distinct backtick widths, each an opener
// without a closer, in about 46,000 characters: a scan per width would read the rest of the text
// once per width (millions of characters); one pass reads it a bounded number of times.
test('Markdown scans backtick runs once, whatever their widths', async () => {
  const source = Array.from({ length: 300 }, (_, index) => `a ${'`'.repeat(index + 1)} x`).join('\n')
  assert.ok(source.length > 45_000 && source.length < 100_000)
  const record = { id: 1, md0: source }
  const app = await mount('/resources/articles/records/1', manifest({ fields: markdownFields([0]) }), (method, path) => (shellRead(method, path) ? incidental(method, path) : path.startsWith('/resources/articles/records/1') ? { body: { data: record, version: 'v1', labels: {}, actions: RECORD_ACTIONS } } : path.startsWith('/audit') ? { body: { data: [], next_cursor: null, actors: NO_ACTORS } } : { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  assert.ok(app.$('.md'), 'it renders')
  const scanned = app.dom.window.__backroomMarkdown.scanned()
  assert.ok(scanned <= 4 * source.length, `${scanned} characters scanned for ${source.length}`)
})

test('laravel-rust 0.3: an upload\'s CSRF token mismatch asks for a reload in its row', async () => {
  const app = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path) => {
    if (method === 'POST' && path === '/uploads') return csrfMismatch
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  })
  await m17Choose(app, 'new.png')
  await sleep(100)
  assert.match(app.$('[data-file-input]').textContent, /This page has expired\. Reload it and try again\./)
})

// ── Panel tenancy ───────────────────────────────────────────────────────────────────────────────

test('a bound admin sees their tenant beside their name and no audit link; an exempt one keeps it', async () => {
  const bound = m10Manifest()
  bound.actor = { ...bound.actor, can_read_audit: false }
  bound.tenancy = { bound: true, tenant: '7' }
  const app = await mount('/', bound, incidental)
  assert.ok(!app.$$('nav a').some((anchor) => anchor.textContent.trim().startsWith('Audit')), 'no Audit log in the sidebar')
  assert.ok(app.dom.window.document.body.textContent.includes('Tenant 7'), 'the tenant beside the name')

  const exempt = m10Manifest()
  exempt.actor = { ...exempt.actor, can_read_audit: true }
  exempt.tenancy = { bound: false, tenant: null }
  const staff = await mount('/', exempt, incidental)
  assert.ok(staff.$$('nav a').some((anchor) => anchor.textContent.trim().startsWith('Audit')), 'the Audit log link stays')
  assert.ok(!staff.dom.window.document.body.textContent.includes('Tenant'), 'no tenant line for exempt staff')
})

// --- Delegated agents, personal tokens, confirmations --------------------------------------------

const m24Personal = { roles: ['editor', 'support'], max_mode: 'standard', max_ttl_seconds: 30 * 86_400, max_per_user: 2 }
const mintReply = { status: 201, body: { data: { token: tokenRecord({ id: 't9', name: 'triage' }) }, reveal: { label: 'API token', value: 'bkrm_m24' } } }

test('a person with personal tokens finds the page and mints only their own agents, under the caps', async () => {
  const schema = manifest({ fields: [], actor: { roles: ['editor'], is_admin: false, can_manage_tokens: false, personal_tokens: m24Personal } })
  const app = await mount('/tokens', schema, (method, path) => (method === 'POST' ? mintReply : incidental(method, path)))
  assert.ok(app.$('a[href="/admin/tokens"]'), 'the nav links the page')
  assert.match(app.$('main').textContent, /Tokens for your own agents/)
  await app.click(app.button('New token'))
  const dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /for 30 days at most/)
  assert.ok(dialog.querySelector('input[placeholder="agent:release-bot"]') === null, 'no actor id: the server names the agent')
  assert.equal(dialog.textContent.includes('Acts for me'), false, 'it always acts for them')
  const mode = dialog.querySelector('select')
  assert.deepEqual([...mode.options].map((option) => option.value), ['read_only', 'standard'], 'nothing above the cap')
  assert.equal(mode.value, 'standard')
  assert.deepEqual([...dialog.querySelectorAll('fieldset label')].map((label) => label.textContent), ['Editor', 'Support'])
  await app.type(dialog.querySelector('input[placeholder="e.g. release bot"]'), 'triage')
  await choose(app, mode, 'read_only')
  dialog.querySelector('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(100)
  const sent = app.calls.find((call) => call.method === 'POST' && call.path === '/tokens').body
  assert.equal(typeof sent.idempotency_key, 'string')
  assert.deepEqual({ ...sent, idempotency_key: undefined }, { name: 'triage', roles: [], access_mode: 'read_only', idempotency_key: undefined })
  assert.ok(app.$('[role=dialog]').textContent.includes('bkrm_m24'))
})

test('without token rights or personal tokens there is no Tokens link', async () => {
  const schema = manifest({ fields: [], actor: { is_admin: false, can_manage_tokens: false, personal_tokens: null } })
  const app = await mount('/', schema, incidental)
  assert.ok(app.$('a[href="/admin/tokens"]') === null)
  // Nor by its address: the not-found page, and no token request.
  const direct = await mount('/tokens', schema, incidental)
  assert.ok(direct.$('[role=dialog]') === null)
  assert.equal(direct.button('New token'), undefined)
  assert.equal(direct.calls.filter((call) => call.path === '/tokens').length, 0)
})

test('an admin\'s "acts for me" token sends the owner, the label and the mode; rows show the mode and the owner', async () => {
  const row = tokenRecord({ name: 'triage', actor_id: 'agent:user:1/triage', roles: ['admin'], read_only: true, access_mode: 'standard', on_behalf_of: 'user:1', created_at: new Date().toISOString() })
  const app = await mount('/tokens', manifest({ fields: [] }), (method) => (method === 'POST' ? mintReply : { body: { data: [row], actors: { human: { 'user:1': 'Ada Admin' }, agent: {}, service: {} } } }))
  const line = app.$('main tbody tr').textContent
  assert.match(line, /for Ada Admin/)
  assert.match(line, /Standard/)
  assert.doesNotMatch(line, /read-only/, 'a delegated token\'s mode, not its stored flag')
  await app.click(app.button('New token'))
  const dialog = app.$('[role=dialog]')
  const modeSelect = () => [...dialog.querySelectorAll('select')].find((select) => [...select.options].some((option) => option.value === 'full'))
  assert.deepEqual([...modeSelect().options].map((option) => option.value), ['read_only', 'full'], 'an undelegated token is read-only or full')
  await app.click([...dialog.querySelectorAll('label')].find((label) => label.textContent.startsWith('Acts for me')).querySelector('input'))
  assert.ok(dialog.querySelector('input[placeholder="agent:release-bot"]') === null)
  assert.deepEqual([...modeSelect().options].map((option) => option.value), ['read_only', 'standard', 'full'])
  assert.equal(modeSelect().value, 'standard')
  await app.type(dialog.querySelector('input[placeholder="e.g. release bot"]'), 'Triage bot')
  await app.type(dialog.querySelector('input[placeholder="e.g. triage"]'), 'triage')
  dialog.querySelector('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(100)
  const sent = app.calls.find((call) => call.method === 'POST' && call.path === '/tokens').body
  assert.deepEqual(sent, { name: 'Triage bot', roles: [], label: 'triage', actor_kind: 'agent', access_mode: 'standard', on_behalf_of: 'user:1' })
})

test('a token that acts for nobody is offered no admin role, and drops one picked while it acted for me', async () => {
  // `boss` is this panel's admin role; the server names the roles a bot may hold.
  const schema = manifest({ fields: [], actor: { roles: ['boss', 'editor', 'support'], bot_roles: ['editor', 'support'] } })
  const app = await mount('/tokens', schema, (method, path) => (method === 'POST' ? mintReply : incidental(method, path)))
  await app.click(app.button('New token'))
  const dialog = app.$('[role=dialog]')
  const boxes = () => [...dialog.querySelectorAll('fieldset label')]
  const names = () => boxes().map((label) => label.textContent)
  const pick = (name) => app.click(boxes().find((label) => label.textContent === name).querySelector('input'))
  const forMe = () => app.click([...dialog.querySelectorAll('label')].find((label) => label.textContent.startsWith('Acts for me')).querySelector('input'))
  assert.deepEqual(names(), ['Editor', 'Support'])
  await forMe()
  assert.deepEqual(names(), ['Boss', 'Editor', 'Support'])
  await pick('Boss')
  await pick('Editor')
  await forMe()
  assert.deepEqual(names(), ['Editor', 'Support'])
  await app.type(dialog.querySelector('input[placeholder="e.g. release bot"]'), 'Release bot')
  await app.type(dialog.querySelector('input[placeholder="agent:release-bot"]'), 'agent:release-bot')
  dialog.querySelector('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(100)
  const sent = app.calls.find((call) => call.method === 'POST' && call.path === '/tokens').body
  assert.deepEqual(sent.roles, ['editor'], 'the admin role is gone, the other kept')
  assert.equal(sent.on_behalf_of, undefined)
})

test('an admin with no other role is told why a token that acts for nobody gets none', async () => {
  const app = await mount('/tokens', manifest({ fields: [] }), incidental)
  await app.click(app.button('New token'))
  const dialog = app.$('[role=dialog]')
  assert.equal(dialog.querySelectorAll('fieldset label').length, 0)
  assert.match(dialog.querySelector('fieldset').textContent, /can't hold an admin role/)
  await app.click([...dialog.querySelectorAll('label')].find((label) => label.textContent.startsWith('Acts for me')).querySelector('input'))
  assert.deepEqual([...dialog.querySelectorAll('fieldset label')].map((label) => label.textContent), ['Admin'])
  assert.doesNotMatch(dialog.querySelector('fieldset').textContent, /can't hold/)
})

test('a confirmation addressed to me says so and offers Confirm / Decline; someone else\'s says whose it is', async () => {
  const mine = m11Approval('a1', { requested_by_id: 'agent:9', on_behalf_of: 'user:1', confirm_by_id: 'user:1', approver_roles: [] })
  const theirs = m11Approval('a2', { on_behalf_of: 'user:2', confirm_by_id: 'user:2', approver_roles: [], decision: { can_decide: false, reason: 'SERVER WORDS', reason_code: 'not_owner' } })
  const rows = { a1: mine, a2: theirs }
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const one = path.match(/^\/approvals\/(a\d)$/)
    return { body: one ? { data: rows[one[1]], actors: m11Names } : { data: [mine, theirs], actors: m11Names } }
  })
  const pane = () => app.$('[aria-label=Request]').textContent
  assert.match(pane(), /Needs your confirmation/)
  assert.match(pane(), /for Ada Admin/)
  assert.ok(app.button('Confirm and run'))
  assert.ok(app.button('Decline'))
  assert.equal(app.button('Approve and run'), undefined)
  assert.ok(app.$$('main li button').some((button) => button.textContent.includes('Confirmation')), 'the list marks it')
  await app.click(app.$$('main li button').find((button) => button.textContent.includes('Story a2')))
  await sleep(100)
  assert.match(pane(), /Needs Bob's confirmation/)
  assert.match(pane(), /Only the person the agent acts for confirms this\./)
  assert.equal(app.button('Confirm and run'), undefined)
})

test('a held delete reads "Delete", never its reserved name', async () => {
  const held = m11Approval('a1', { action_name: '@delete', side_effect: 'destructive', requested_by_id: 'agent:9', on_behalf_of: 'user:1', confirm_by_id: 'user:1', approver_roles: [] })
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : /^\/approvals\/a1$/.test(path) ? { body: { data: held, actors: m11Names } } : { body: { data: [held], actors: m11Names } }))
  const shown = app.$('main').textContent
  assert.match(shown, /Delete/)
  assert.doesNotMatch(shown, /@delete/)
})

test('the queue says "deletes" of a delete alone; another request that can’t be undone says that', async () => {
  const names = ['@delete', '@force_delete', 'refund', 'publish']
  const rows = names.map((action_name, index) => m11Approval(`a${index}`, { action_name, side_effect: action_name === 'publish' ? 'mutating' : 'destructive' }))
  const app = await mount('/approvals', m11Schema(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: { data: rows.find((row) => path === `/approvals/${row.id}`) ?? rows, actors: m11Names } }))
  const said = app.$$('[aria-label=Requests] li').map((row) => /deletes|Can't be undone/.exec(row.textContent)?.[0] ?? null)
  assert.deepEqual(said, ['deletes', 'deletes', "Can't be undone", null])
})

test('the audit log filters by the person agents acted for and names them on the line', async () => {
  const row = auditRow({ id: 'e1', event: 'resource.updated', actor_id: 'agent:9', actor_kind: 'agent', on_behalf_of: 'user:2' })
  const app = await mount('/audit?on_behalf_of=user%3A2', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { data: [row], page: 1, per_page: 50, total: 1, actors: m11Names } } : incidental(method, path)))
  assert.ok(app.calls.some((call) => call.path.startsWith('/audit?') && new URLSearchParams(call.path.split('?')[1]).get('on_behalf_of') === 'user:2'))
  assert.match(app.$('main').textContent, /Acting for/, 'the active filter shows')
  assert.match(app.$('main section li').textContent, /for Bob/)
})

test('one click runs a read-only action with no input, no confirm, no approval, no queue, no secret and no preview', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const { oneClick } = app.dom.window.__backroomPresentation
  const base = actionEntry({ name: 'check', label: 'Check', description: '', side_effect: 'read_only', input_schema: { type: 'object', properties: {} }, target: 'standalone', placement: ['index'], approval: null })
  assert.equal(oneClick(base), true)
  assert.equal(oneClick({ ...base, side_effect: 'mutating' }), false)
  assert.equal(oneClick({ ...base, input_schema: m27Note }), false)
  assert.equal(oneClick({ ...base, confirm_text: 'Sure?' }), false)
  assert.equal(oneClick({ ...base, approval: { by: ['admin'], ttl_seconds: 60 } }), false)
  assert.equal(oneClick({ ...base, queued: { timeout_seconds: 60 } }), false)
  assert.equal(oneClick({ ...base, reveals: true }), false)
  assert.equal(oneClick({ ...base, preview: true }), false)
  const page = await mount('/pages/ops', m17PageSchema([{ kind: 'actions', id: 'actions-1', label: 'Checks', inline: false, actions: [m27PageAction('check_links', 'Check links', { side_effect: 'read_only', input_schema: { type: 'object', properties: {} } })] }], { actions: [] }), (method, path) =>
    method === 'POST' ? { body: completed({ message: '3 links are broken.' }) } : incidental(method, path))
  await page.click(page.button('Check links'))
  assert.deepEqual(page.writes(), [{ method: 'POST', path: '/resources/page.ops/actions/check_links', body: { target_ids: [], input: {} } }])
  assert.match(page.$('[role=dialog]').textContent, /3 links are broken\./, 'the result in the usual dialog')
})

test('approvals, runs and audit rows of a page action name the page and the action, with no record link', async () => {
  const schema = m17PageSchema([{ kind: 'actions', id: 'actions-1', label: 'Checks', inline: false, actions: [m27PageAction('hold_all', 'Hold all orders')] }], { actions: [] })
  const approval = { ...m11Approval('a1'), resource_slug: 'page.ops', action_name: 'hold_all', target_ids: [], target_count: 0 }
  const app = await mount('/approvals', schema, (_, path) => requestsReply(path, [approval]))
  const text = app.$('main').textContent
  assert.match(text, /Hold all orders · Operations/)
  const gone = { ...approval, resource_slug: 'page.retired', action_name: 'purge_all' }
  const after = await mount('/approvals', schema, (_, path) => requestsReply(path, [gone]))
  assert.match(after.$('main').textContent, /page\.retired/, 'a removed page falls back to its slug')
  const audit = await mount('/audit', schema, (method, path) => (path.startsWith('/audit') ? { body: auditPage([auditRow({ id: 'r1', event: 'action.executed', resource_slug: 'page.ops', action_name: 'hold_all', subject_id: null })]) } : incidental(method, path)))
  assert.match(audit.$('main').textContent, /Hold all orders/)
  assert.ok(audit.$('main a[href*="/resources/page.ops"]') === null, 'no record link')
  // Even a row that names a subject or targets (a page action's target) links no record.
  const named = await mount('/audit', schema, (method, path) => (path.startsWith('/audit') ? { body: auditPage([auditRow({ id: 'r2', event: 'action.executed', resource_slug: 'page.ops', action_name: 'hold_all', subject_id: '7', subject_title: 'Seven' })]) } : incidental(method, path)))
  assert.match(named.$('main').textContent, /Seven/)
  assert.ok(named.$('main a[href*="/resources/page.ops"]') === null, 'no record link from a named subject')
  const targeted = await mount('/approvals', schema, (_, path) => requestsReply(path, [{ ...approval, target_ids: ['7'], target_count: 1 }]))
  assert.ok(targeted.$('main a[href*="/resources/page.ops"]') === null, 'no record link from a single target')
  const failed = await mount('/runs/r9', schema, (method, path) => (path === '/runs/r9' ? { body: { data: runView('r9', { resource: 'page.ops', action: 'hold_all', action_label: 'Hold all orders', status: 'succeeded', outcomes: { failed: [{ id: '7', reason: 'Locked.' }], skipped: [] } }), actors: NO_ACTORS } } : path.startsWith('/runs') ? { body: runsPage([]) } : incidental(method, path)))
  assert.match(failed.$('main').textContent, /#7/)
  assert.ok(failed.$('main a[href*="/resources/page.ops"]') === null, 'no record link from a failed target')
})

test('a page group\'s resource action refreshes the page\'s items, at once and when its queued run ends', async () => {
  const sections = [
    { kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('late', 'value')] },
    { kind: 'actions', id: 'actions-1', label: 'Feeds', inline: false, actions: [] },
  ]
  const schema = m17PageSchema(sections, { actions: [] })
  const rebuild = actionEntry({ name: 'rebuild', label: 'Rebuild', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'standalone', placement: ['index'], approval: null, queued: { timeout_seconds: 60 } })
  schema.resources[0].actions.push(rebuild)
  sections[1].actions = [headerAction('articles', schema.resources[0].actions[0]), headerAction('articles', rebuild)]
  let run = 'running'
  const app = await mount('/pages/ops', schema, (method, path) => {
    if (path.startsWith('/pages/ops/items/late')) return { body: m27Item('late', valueCard(3)) }
    if (method === 'POST' && path === '/resources/articles/actions/rebuild') return { status: 202, body: { status: 'queued', run_id: 'r7', queued_at: new Date().toISOString() } }
    if (method === 'POST') return { body: completed({ message: 'Imported.' }) }
    if (path === '/runs/r7') return { body: { data: runView('r7', { resource: 'articles', action: 'rebuild', action_label: 'Rebuild', status: run }), actors: NO_ACTORS } }
    if (path.startsWith('/runs')) return { body: runsPage([]) }
    return incidental(method, path)
  })
  const lateReads = () => app.calls.filter((call) => call.path.startsWith('/pages/ops/items/late')).length
  let before = lateReads()
  await app.click(app.button('Import feed'))
  assert.equal(app.writes().at(-1).path, '/resources/articles/actions/import_feed')
  await sleep(200)
  assert.ok(lateReads() > before, 'a completed resource action refreshes the page')
  await app.click(dialogButton(app, 'Close'))
  await app.click(app.button('Rebuild'))
  await app.click(dialogButton(app, 'Rebuild'))
  assert.equal(app.writes().at(-1).path, '/resources/articles/actions/rebuild')
  await sleep(200)
  before = lateReads()
  run = 'succeeded'
  await sleep(2600)
  assert.ok(lateReads() > before, 'and so does its queued run when it ends')
})

test('a page\'s items refresh after a run that landed when the panel had changed', async () => {
  const sections = [
    { kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('late', 'value')] },
    { kind: 'actions', id: 'actions-1', label: 'Feeds', inline: false, actions: [] },
  ]
  const schema = m17PageSchema(sections, { actions: [] })
  sections[1].actions = [headerAction('articles', schema.resources[0].actions[0])]
  const app = await mount('/pages/ops', schema, (method, path) => {
    if (path.startsWith('/pages/ops/items/late')) return { body: m27Item('late', valueCard(3)) }
    if (method === 'POST') return { delay: 400, body: completed({ message: 'Imported.' }) }
    return incidental(method, path)
  })
  const lateReads = () => app.calls.filter((call) => call.path.startsWith('/pages/ops/items/late')).length
  app.button('Import feed').click()
  await waitFor(() => app.writes().length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await sleep(150)
  const before = lateReads()
  await waitFor(() => toastTexts(app).some((text) => /Imported\./.test(text)))
  await waitFor(() => lateReads() > before)
})

test('a run already watched still refreshes the page that started it', async () => {
  let run = 'running'
  const app = await mount('/pages/ops', m27Page([m27Slot('late', 'value')]), (method, path) => {
    if (path.startsWith('/pages/ops/items/late')) return { body: m27Item('late', valueCard(3)) }
    if (path === '/runs/r8') return { body: { data: runView('r8', { status: run }), actors: NO_ACTORS } }
    if (path.startsWith('/runs')) return { body: runsPage([]) }
    return incidental(method, path)
  })
  const { watch: watchRun } = app.dom.window.__backroomRuns
  const reads = () => app.calls.filter((call) => call.path.startsWith('/pages/ops/items/late')).length
  watchRun('r8')
  watchRun('r8', 'ops')
  const before = reads()
  run = 'succeeded'
  await sleep(2600)
  assert.ok(reads() > before, 'the page refreshed when the run ended')
})

test('the dialog stays open until the probe answers; a created choice and its notice end with their scope', async () => {
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') return { status: 201, body: { data: { id: 9, name: body.name }, version: 'v1', links: {} } }
    if (path.startsWith('/resources/articles/options?field=country_id')) return { body: { data: [{ value: 1, label: 'NL' }, { value: 2, label: 'DE' }] } }
    if (path.startsWith('/resources/articles/options?field=city_id') && params(path).get('key') === '9') return { body: { data: [{ value: 9, label: 'Utrecht' }] }, delay: 400 }
    if (path.startsWith('/resources/articles/options?field=city_id') && params(path).get('with[country_id]') === '2') return { body: { data: [{ value: 3, label: 'Berlin' }] } }
    return incidental(method, path)
  })
  await sleep(250)
  await choose(app, group(app, 'country_id').querySelector('select'), '1')
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  await app.type(dialogForm(app).querySelector('input'), 'Utrecht')
  dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(150)
  assert.ok(app.$('[role=dialog]'), 'the dialog waits for the probe')
  await sleep(500)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(group(app, 'city_id').querySelector('select').value, '9')
  await choose(app, group(app, 'country_id').querySelector('select'), '2')
  await sleep(300)
  const labels = [...group(app, 'city_id').querySelectorAll('select option')].map((option) => option.textContent)
  assert.ok(labels.includes('Berlin'), labels.join())
  assert.ok(!labels.includes('Utrecht'), `another country's created city isn't offered: ${labels.join()}`)
})

test('a created record the field can\'t take stays created with a notice; a create without data sends no probe', async () => {
  let hidden = false
  const app = await mount('/resources/articles/new', m28bInline(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/cities') return hidden ? { status: 201, body: { saved: true, id: null, data: null } } : { status: 201, body: { data: { id: 9, name: body.name }, version: 'v1', links: {} } }
    if (path.startsWith('/resources/articles/options?field=country_id')) return { body: { data: [{ value: 1, label: 'NL' }] } }
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Kept')
  await sleep(250)
  await choose(app, group(app, 'country_id').querySelector('select'), '1')
  const create = async () => {
    await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
    await app.type(dialogForm(app).querySelector('input'), 'Elsewhere')
    dialogForm(app).dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
    await sleep(250)
  }
  await create()
  assert.equal(group(app, 'city_id').querySelector('[data-inline-notice]')?.textContent, 'Created city, but it can\'t be chosen here.')
  assert.equal(group(app, 'city_id').querySelector('select').value, '', 'nothing is chosen')
  hidden = true
  const probes = () => app.calls.filter((call) => params(call.path).get('key')).length
  const before = probes()
  await create()
  assert.equal(probes(), before, 'no key, no probe')
  assert.equal(group(app, 'city_id').querySelector('[data-inline-notice]')?.textContent, 'Created, but it can\'t be chosen here.')
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(app.fieldInput('title').value, 'Kept')
})

test('Approvals hides where none can happen and appears once the inbox has one to see', async () => {
  let visible = false
  const schema = m10Manifest()
  schema.panel = { ...schema.panel, has_approvals: false }
  const app = await mount('/', schema, (method, path) => (path === '/inbox' ? { body: inbox({ has_approvals: visible, approvals_waiting: visible ? 2 : 0 }) } : incidental(method, path)))
  const navLabels = () => app.$$('aside nav a').map((anchor) => anchor.textContent.trim())
  assert.ok(!navLabels().some((label) => label.startsWith('Approvals')), navLabels().join('|'))
  const paletteHas = async () => {
    app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true }))
    await sleep(50)
    const found = app.$$('[role=option]').some((option) => option.textContent.includes('Approvals'))
    app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    app.$('input[role=combobox]')?.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await sleep(50)
    return found
  }
  assert.equal(await paletteHas(), false, 'nor in the palette')
  const schemas = app.calls.filter((call) => call.path === '/schema').length
  visible = true
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  for (let tries = 0; tries < 20 && !navLabels().some((label) => label.startsWith('Approvals')); tries++) await sleep(50)
  assert.ok(navLabels().some((label) => label.startsWith('Approvals')), 'the inbox reveals it')
  const approvalsLink = app.$$('aside nav a').find((anchor) => anchor.textContent.trim().startsWith('Approvals'))
  assert.equal(approvalsLink.querySelector('span:last-child')?.textContent, '2', 'and its badge counts what waits')
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, schemas, 'without reading /schema again')
  assert.equal(await paletteHas(), true, 'and the palette offers it')

  // A manifest without the flag (an older server) shows it, as before.
  const legacy = await mount('/', m10Manifest(), incidental)
  assert.ok(legacy.$$('aside nav a').some((anchor) => anchor.textContent.trim().startsWith('Approvals')))
})

test('the bundle reads its fonts from overridable tokens', () => {
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  assert.match(css, /--font-sans:/, 'the sans token is declared')
  assert.match(css, /--font-mono:/, 'and the mono one')
  assert.match(css, /font-family:var\(--font-sans\)/, 'the page font reads the token')
  assert.match(css, /\.md code\{[^}]*font-family:var\(--font-mono\)/, 'and so does inline code')
})

test('menus follow the menu-button keys, and focus the trigger before an item runs', async () => {
  const app = await mount('/resources/articles', m10Manifest(), () => ({ body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature']) } }))
  const trigger = app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]')
  const active = () => app.dom.window.document.activeElement
  const items = () => app.$$('[role=menu] [role=menuitem]:not([disabled])')
  trigger.focus()

  // ↓ opens at the first item, ↑ at the last; both are handled (default prevented).
  assert.equal(m31Key(app, trigger, 'ArrowDown'), false)
  await sleep(30)
  assert.ok(active() === items()[0], 'first item')
  assert.ok(items().length >= 3, items().map((item) => item.textContent).join('|'))
  m31Key(app, active(), 'End')
  assert.ok(active() === items().at(-1), 'End')
  m31Key(app, active(), 'ArrowDown')
  assert.ok(active() === items()[0], 'wraps')
  m31Key(app, active(), 'ArrowUp')
  assert.ok(active() === items().at(-1), 'wraps back')
  m31Key(app, active(), 'Home')
  assert.ok(active() === items()[0], 'Home')
  m31Key(app, active(), 'Escape')
  await sleep(30)
  assert.ok(app.$('[role=menu]') === null, 'Escape closes')
  assert.ok(active() === trigger, 'and focuses the trigger')

  assert.equal(m31Key(app, trigger, 'ArrowUp'), false)
  await sleep(30)
  assert.ok(active() === items().at(-1), 'last item')
  // Tab leaves from the trigger, so the browser's own move goes on from there.
  assert.equal(m31Key(app, active(), 'Tab'), true, 'Tab keeps its default')
  await sleep(30)
  assert.ok(app.$('[role=menu]') === null, 'Tab closes')
  assert.ok(active() === trigger)
  m31Key(app, trigger, 'ArrowDown')
  await sleep(30)
  assert.equal(m31Key(app, active(), 'Tab', { shiftKey: true }), true)
  await sleep(30)
  assert.ok(app.$('[role=menu]') === null, 'Shift+Tab closes')
  assert.ok(active() === trigger)

  // Enter and Space are the button's click: it opens at the first item.
  await app.click(trigger)
  assert.ok(active() === items()[0], 'a click focuses the first item')
  // An item that opens a dialog: the dialog gives focus back to the trigger, not to <body>.
  await app.click(items().find((item) => item.textContent === 'Publish'))
  assert.ok(app.$('[role=dialog]'), 'the confirmation')
  m31Key(app, active(), 'Escape')
  await sleep(50)
  assert.ok(app.$('[role=dialog]') === null)
  assert.ok(active() === trigger, 'focus came back to the trigger')
})

test('Approvals joins the top bar once the inbox has one to see', async () => {
  let visible = false
  const app = await mount('/', m31Manifest({ has_approvals: false }), m31Api((_, path) => (path === '/inbox' ? { body: inbox({ has_approvals: visible, approvals_waiting: visible ? 4 : 0 }) } : null)))
  const labels = () => [...m31Bar(app).querySelectorAll(':scope > a')].map((anchor) => anchor.textContent)
  assert.ok(!labels().some((label) => label.startsWith('Approvals')), labels().join('|'))
  visible = true
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  for (let tries = 0; tries < 20 && !labels().some((label) => label.startsWith('Approvals')); tries++) await sleep(50)
  assert.ok(labels().includes('Approvals4'), labels().join('|'))
})

test('Governance with one entry is a direct link in the top bar', async () => {
  const schema = m31Manifest()
  schema.actor = { ...schema.actor, can_read_audit: true, can_manage_tokens: false }
  const app = await mount('/', schema, m31Api())
  const audit = [...m31Bar(app).querySelectorAll(':scope > a')].find((anchor) => anchor.textContent === 'Audit log')
  assert.ok(audit, 'Audit log is a link')
  assert.equal(audit.getAttribute('href'), '/admin/audit')
  assert.equal(m31Trigger(app, 'Governance'), undefined, 'no Governance menu')
})

test('a file input uploads at request time to @action.input; a failed run keeps the token, a lost one uploads again', async () => {
  const uploads = m29Uploads()
  let reply = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { note: ['Too short.'] } } } }
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const upload = uploads(method, path)
    if (upload) return upload
    if (method === 'POST' && path === '/resources/articles/actions/import_prices') return reply
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await m29OpenImport(app)
  assert.equal(app.$('[data-field=file]').tagName, 'DIV', 'a file control is never inside a <label>')
  await m29Choose(app, ['prices.csv'])
  assert.match(app.$('[data-action-files]').textContent, /prices\.csv/)
  assert.equal(m29UploadCalls(app).length, 0, 'nothing is uploaded on pick')
  await app.click(dialogButton(app, 'Run import prices'))
  await sleep(50)
  const [upload] = m29UploadCalls(app)
  assert.deepEqual([upload.body.get('resource'), upload.body.get('field')], ['articles', '@import_prices.file'])
  assert.deepEqual(app.writes().at(-1).body, { target_ids: [], input: { file: { upload: 'upl_1' } } })
  assert.match(app.$('[data-field=note]').textContent, /Too short\./)

  // Another input's 422 consumed nothing: the next submit resends the same token.
  reply = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { file: ['The upload expired.'] }, field_keys: { file: [{ key: 'rule.upload_lost', params: {} }] } } } }
  await app.type(app.fieldInput('Note'), 'Spring')
  await app.click(dialogButton(app, 'Run import prices'))
  await sleep(50)
  assert.equal(m29UploadCalls(app).length, 1)
  assert.deepEqual(app.writes().at(-1).body.input, { file: { upload: 'upl_1' }, note: 'Spring' })

  // `rule.upload_lost` drops the cache: the next submit uploads the file again.
  reply = { body: completed({ message: 'Imported.' }) }
  await app.click(dialogButton(app, 'Run import prices'))
  await sleep(50)
  assert.equal(m29UploadCalls(app).length, 2)
  assert.deepEqual(app.writes().at(-1).body.input, { file: { upload: 'upl_2' }, note: 'Spring' })
  assert.ok(app.$('[role=dialog]') === null)
})

test('a dry run uploads, runs with the same token, and its key follows each file\'s name, size and time', async () => {
  const uploads = m29Uploads()
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import({ preview: true })), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const upload = uploads(method, path)
    if (upload) return upload
    if (path.endsWith('/dry-run')) return { body: dryRun({ targets: dryTargets(0, 0), queued: null }) }
    if (method === 'POST') return { body: completed({ message: 'Imported.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await m29OpenImport(app)
  await m29Choose(app, ['prices.csv'])
  await app.click(dialogButton(app, 'Review'))
  await sleep(50)
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/articles/actions/import_prices/dry-run', body: { target_ids: [], input: { file: { upload: 'upl_1' } } } })
  // Another file is another input: it needs its own review.
  await app.click(app.$('[data-action-files] button[aria-label="Remove prices.csv"]'))
  await m29Choose(app, ['other.csv'])
  await app.click(dialogButton(app, 'Review'))
  await sleep(50)
  assert.equal(app.writes().at(-1).path, '/resources/articles/actions/import_prices/dry-run', 'a changed file is reviewed again, not run')
  assert.deepEqual(app.writes().at(-1).body.input, { file: { upload: 'upl_2' } })
  await app.click(dialogButton(app, 'Run import prices'))
  await sleep(50)
  assert.equal(m29UploadCalls(app).length, 2, 'the run reuses the reviewed token')
  assert.deepEqual(app.writes().at(-1), { method: 'POST', path: '/resources/articles/actions/import_prices', body: { target_ids: [], input: { file: { upload: 'upl_2' } } } })
})

test('the run page shows the artifact with its download link', async () => {
  const result = { message: 'Exported.', download: { name: 'prices.xlsx', url: '/admin/api/v2/runs/r1/artifact' }, artifact: { name: 'prices.xlsx', type: 'application/zip', size: 4096 } }
  const app = await mount('/runs/r1', m10Manifest(), (_, path) =>
    path === '/runs/r1' ? { body: { data: runView('r1', { status: 'succeeded', can_cancel: false, finished_at: new Date().toISOString(), result }), actors: NO_ACTORS } } : { body: inbox() })
  await mainReady(app)
  const link = app.$('main a[href="/admin/api/v2/runs/r1/artifact"]')
  assert.ok(link)
  assert.match(link.textContent, /Download prices\.xlsx \(4\.0 KB\)/)
})

test('only declared upload inputs are file chips, and only the approval\'s own pending input route is a link', async () => {
  const file = (name, extra = {}) => ({ name, type: 'text/csv', size: 1536, ...extra })
  const ownUrl = '/admin/api/v2/approvals/a1/inputs/f1'
  const forged = m11Approval('a1', {
    action_name: 'import_prices',
    input: {
      file: file('evil.csv', { download_url: 'https://evil.example.com/steal' }),
      docs: [file('js.csv', { download_url: 'javascript:alert(1)' }), file('up.csv', { download_url: '/admin/api/v2/approvals/a1/inputs/../../tokens' }), file('other.csv', { download_url: '/admin/api/v2/approvals/a2/inputs/f1' })],
      // A free-form input shaped like a file: drawn as a value, never as a chip.
      meta: file('lookalike.csv', { download_url: ownUrl }),
    },
  })
  const schema = m29ApprovalSchema()
  schema.identity = M18B_ADMIN
  const app = await mount('/approvals/a1', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/approvals/a1' ? { body: { data: forged, actors: m11Names } } : { body: { data: [forged], actors: m11Names } },
  { bootstrap: { identity: M18B_ADMIN } })
  const chips = app.$$('[data-input-file]')
  assert.deepEqual(chips.map((chip) => chip.textContent), ['evil.csv (text/csv, 1.5 KB)', 'js.csv (text/csv, 1.5 KB)', 'up.csv (text/csv, 1.5 KB)', 'other.csv (text/csv, 1.5 KB)'])
  assert.ok(chips.every((chip) => chip.tagName === 'SPAN'), chips.map((chip) => chip.tagName).join(','))
  assert.equal(app.$$('main a[href*="evil"], main a[href^="javascript"]').length, 0)
  assert.match(app.$('main').textContent, /lookalike\.csv/, 'the look-alike shows as a value')

  // The own route is a link only while the request is pending.
  const decided = m11Approval('a1', { action_name: 'import_prices', status: 'rejected', decision: { can_decide: false, reason: null }, decided_by_id: 'user:2', input: { file: file('prices.csv', { download_url: ownUrl }) } })
  const later = await mount('/approvals/a1', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/approvals/a1' ? { body: { data: decided, actors: m11Names } } : { body: { data: [decided], actors: m11Names } },
  { bootstrap: { identity: M18B_ADMIN } })
  assert.equal(later.$('[data-input-file]')?.tagName, 'SPAN')
})

test('a run artifact without a link has its own text, not an approval input\'s', async () => {
  const result = { message: 'Exported.', artifact: { name: 'prices.xlsx', type: 'application/zip', size: 4096 } }
  const catalog = { locale: 'ru', name: 'Русский', strings: { 'run.artifact_file': 'Файл {name}', 'approval.input_file': 'Вход {name}' }, app: {} }
  const app = await mount('/runs/r1', m10Manifest(), (_, path) => {
    if (path === '/admin/lang/ru.test.json') return { body: catalog }
    return path === '/runs/r1' ? { body: { data: runView('r1', { status: 'succeeded', can_cancel: false, finished_at: new Date().toISOString(), result }), actors: NO_ACTORS } } : { body: inbox() }
  }, { bootstrap: ruBootstrap })
  await mainReady(app)
  assert.match(app.$('main').textContent, /Файл prices\.xlsx/)
  assert.doesNotMatch(app.$('main').textContent, /Вход prices/)
})

test('craft: the header run indicator shows a count and a short-lived ring, never a spinner', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path === '/inbox' ? { body: inbox({ runs_active: 2 }) } : incidental(method, path)))
  await sleep(100)
  const slot = app.$('[data-header-slot="runs"]')
  assert.ok(slot.querySelector('.animate-spin') === null, 'no spinner')
  if (slot.querySelector('[data-count]')) {
    assert.equal(slot.querySelector('[data-count]').textContent, '2')
    assert.ok(slot.querySelector('[data-run-live]'), 'the live ring while runs are active')
    assert.equal(slot.querySelector('a').getAttribute('data-active'), 'true')
  }
})

/** Opens a previewing action whose dry run says `hidden` planned columns are hidden from the viewer; returns the summary's text. */
async function hiddenDryRun(hidden) {
  const schema = withAction(m10Manifest(), actionEntry({ name: 'replan', label: 'Replan', side_effect: 'mutating', target: 'records', placement: ['row'], preview: true }))
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/dry-run')) return { body: dryRun({ targets: dryTargets(1, 1), queued: null, changes: hidden ? null : [], changes_hidden: hidden }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, ...offering(rows3(), ['publish', 'feature', 'replan']) } }
  })
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Replan'))
  await waitFor(() => app.$('[data-dry-run]'))
  return app.$('[data-dry-run]').textContent
}

test('an action dry run with no hidden changes shows no count', async () => {
  assert.equal(await hiddenDryRun(0), '1 match · 1 will run', 'no note, and no stray 0')
})

test('an action dry run with hidden changes says so', async () => {
  assert.equal(await hiddenDryRun(2), '1 match · 1 will runSome planned values are hidden from you.')
})

test('a request that skips some targets says how many will run and why the rest won\'t', async () => {
  const approval = approvalView({
    target_ids: ['1', '2', '3'], target_count: 3, matched_count: 5,
    skips: [{ reason: 'Not found, or not in your scope.', count: 1 }, { reason: 'Already published.', count: 1 }],
    rejected: [{ id: '9', reason_code: 'refused', reason: 'Already published.' }],
  })
  const app = await mount('/approvals', m10Manifest(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: named(path === '/approvals/a1' ? approval : [approval]) }))
  const skips = app.$('main [data-skips]')?.textContent ?? ''
  for (const part of [/3 of 5 will run; 2 skipped/, /1 skipped: Not found, or not in your scope\./, /1 skipped: Already published\./, /#9 Already published\./]) assert.match(skips, part)
  assert.equal(app.$('main [data-skips] a')?.getAttribute('href'), '/admin/resources/articles/records/9', 'a skipped record this viewer may open links to it')

  const plain = await mount('/approvals', m10Manifest(), (method, path) => (shellRead(method, path) ? incidental(method, path) : { body: named(path === '/approvals/a1' ? approvalView() : [approvalView()]) }))
  assert.ok(plain.$('main [data-skips]') === null, 'nothing when every target runs')
})

// --- What a request says, and taking it back -----------------------------------------------------

/** `GET /approvals…` answering `one(id)` for a single read and `rows()` for a list. */
const requestsApi = (one, rows, post) => (method, path) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'POST') return post(path)
  const id = path.match(/^\/approvals\/([^/?]+)$/)?.[1]
  return id ? one(id) : { body: { data: rows(), actors: m11Names } }
}
const detailOf = (app) => app.$('[aria-label=Request]')
const linkOf = (app, text) => [...detailOf(app).querySelectorAll('a')].find((link) => link.textContent === text)

test('a request shows what its action does and why it was asked, as typed', async () => {
  const reason = 'First line.\n**Not bold** <img src=x onerror=alert(1)> https://example.com'
  // The viewer may not run it, so the manifest doesn't list it.
  const row = m11Approval('a1', { action_name: 'issue_refund', action_label: 'Refund the buyer', action_description: 'Sends the money back.', request_reason: reason })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  assert.match(detailOf(app).querySelector('h2').textContent, /^Refund the buyer → Story a1$/)
  assert.match(app.$('[aria-label=Requests]').textContent, /Refund the buyer/)
  assert.equal(app.$('[data-action-description]').textContent, 'Sends the money back.')
  const said = app.$('[data-request-reason]')
  assert.match(said.textContent, /^moderator says:/)
  const quote = said.querySelector('blockquote')
  assert.equal(quote.textContent, reason)
  assert.equal(quote.children.length, 0, 'no markup and no links')
  assert.ok(quote.className.includes('whitespace-pre-wrap'))

  // An app without the action any more: its name, in words.
  const gone = { ...row, action_label: null, action_description: null, request_reason: null }
  const other = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: gone, actors: m11Names } }), () => [gone]))
  assert.match(detailOf(other).querySelector('h2').textContent, /^Issue refund →/)
  assert.ok(other.$('[data-action-description]') === null && other.$('[data-request-reason]') === null)
})

test('the snapshot says when it was taken and opens the record it can', async () => {
  const mounted = (extra, schema = m11Schema()) => {
    const row = m11Approval('a1', extra)
    return mount('/approvals/a1', schema, requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  }
  const one = await mounted({})
  assert.match(detailOf(one).textContent, /Record when requested/)
  assert.equal(linkOf(one, 'Open record').getAttribute('href'), '/admin/resources/articles/records/1')
  // Where the viewer may look in the trash, the link finds the record there too.
  const trash = await mounted({}, withTrash(m11Schema()))
  assert.equal(linkOf(trash, 'Open record').getAttribute('href'), '/admin/resources/articles/records/1?trashed=1')
  // Two records, one of them in sight: which one would the link mean?
  const several = await mounted({ target_count: 2 })
  assert.match(detailOf(several).textContent, /Records when requested/)
  assert.equal(linkOf(several, 'Open record'), undefined)
  several.dom.window.document.body.dispatchEvent(new several.dom.window.KeyboardEvent('keydown', { key: 'o', bubbles: true }))
  await sleep(50)
  assert.equal(several.dom.window.location.pathname, '/admin/approvals/a1')
})

test('Waiting reads its first request in full, and the next one after a decision, for what changed', async () => {
  const listed = (id) => m11Approval(id)
  const full = { a1: { ...listed('a1'), changed_since: [{ id: '1', fields: ['title', 'status'] }] }, a2: { ...listed('a2'), changed_since: [{ id: '2', fields: ['title'] }] } }
  let decided = false
  const app = await mount('/approvals', m11Schema(), requestsApi(
    (id) => ({ body: { data: decided && id === 'a1' ? { ...full.a1, status: 'executed', decision_kind: 'approved', changed_since: null } : full[id], actors: m11Names } }),
    () => (decided ? [listed('a2')] : [listed('a1'), listed('a2')]),
    () => { decided = true; return { body: { data: { ...full.a1, status: 'executed', decision_kind: 'approved', changed_since: null }, actors: m11Names } } },
  ))
  await waitFor(() => app.$('[data-changed-since]'))
  assert.match(app.$('[data-changed-since]').textContent, /Changed since it was requested: title, status\. Approving may not run it\./)
  assert.ok(!app.button('Approve and run').disabled, 'the decision checks for itself')
  await app.click(app.button('Approve and run'))
  await waitFor(() => /Story a2/.test(detailOf(app)?.querySelector('h2')?.textContent ?? ''))
  await waitFor(() => app.$('[data-changed-since]'))
  assert.match(app.$('[data-changed-since]').textContent, /requested: title\./)
})

test('a late or failed read of a request never warns about another one', async () => {
  const rows = [m11Approval('a1'), m11Approval('a2')]
  const app = await mount('/approvals', m11Schema(), requestsApi(
    (id) => (id === 'a1' ? { body: { data: { ...rows[0], changed_since: [{ id: '1', fields: ['title'] }] }, actors: m11Names }, delay: 300 } : { body: { data: { ...rows[1], changed_since: [] }, actors: m11Names } }),
    () => rows,
  ))
  assert.match(detailOf(app).querySelector('h2').textContent, /Story a1/, 'the list row is usable meanwhile')
  app.dom.window.document.body.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'j', bubbles: true }))
  await sleep(500)
  assert.match(detailOf(app).querySelector('h2').textContent, /Story a2/)
  assert.ok(app.$('[data-changed-since]') === null)

  const failed = await mount('/approvals', m11Schema(), requestsApi(() => ({ status: 503, body: { error: { code: 'busy', message: 'Busy.' } } }), () => rows))
  await sleep(100)
  assert.match(detailOf(failed).querySelector('h2').textContent, /Story a1/)
  assert.ok(failed.$('[data-changed-since]') === null && failed.button('Approve and run'))
})

test('the first request opens after its read in advance failed', async () => {
  let reads = 0
  const app = await mount('/approvals', m11Schema(), requestsApi(
    (id) => (++reads === 1 ? { status: 503, body: { error: { code: 'busy', message: 'Busy.' } } } : { body: { data: m11Approval(id), actors: m11Names } }),
    () => [m11Approval('a1'), m11Approval('a2')],
  ))
  await sleep(100)
  assert.equal(reads, 1)
  await app.click([...app.$('[aria-label=Requests]').querySelectorAll('button')].find((row) => /Story a1/.test(row.textContent)))
  await sleep(100)
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a1')
  assert.match(detailOf(app)?.querySelector('h2')?.textContent ?? '', /Story a1/)
  assert.equal(reads, 2)
})

test('an approver who may not import reads what the request does', async () => {
  const row = m11Approval('a1', { action_name: '@import', action_label: 'Commit import', target_ids: [], target_count: 0, diff_preview: null })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  assert.match(detailOf(app).querySelector('h2').textContent, /^Commit import/)
})

test('a built-in brings its own words to an approver who may not run it', async () => {
  const row = m11Approval('a1', { action_name: '@attach.tag_list', action_label: 'Attach keywords', action_description: 'Links keywords to the record.' })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  assert.match(detailOf(app).querySelector('h2').textContent, /^Attach keywords → Story a1/)
  assert.equal(app.$('[data-action-description]').textContent, 'Links keywords to the record.')
})

test('in another language, a built-in\'s words come from backroom\'s own keys', async () => {
  // The server's label and description are English; the relation's name is the app's.
  const row = m11Approval('a1', { action_name: '@attach.tag_list', action_label: 'Attach keywords', action_description: 'Links keywords to one record.' })
  const catalog = {
    ...ruCatalog(),
    strings: { ...ruCatalog().strings, 'action.attach': 'Привязать: {relation}', 'action.attach_description': 'Привязывает к одной записи: {relation}.' },
    app: { ...ruCatalog().app, Keywords: 'Ключевые слова' },
  }
  const schema = m11Schema()
  schema.resources[0].fields.push({ ...field('tag_list', keysSchema, manyHints('field', { target: 'tags' })), title: 'Keywords' })
  const api = requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row])
  const app = await mount('/approvals/a1', schema, (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : api(method, path)), { bootstrap: ruBootstrap })
  assert.match(detailOf(app).querySelector('h2').textContent, /^Привязать: ключевые слова → Story a1/)
  assert.equal(app.$('[data-action-description]').textContent, 'Привязывает к одной записи: Ключевые слова.')
})

test('every changed record can be shown', async () => {
  const ids = ['1', '2', '3', '4', '5', '6']
  const row = m11Approval('a1', {
    target_ids: ids, target_count: 6, diff_preview: { targets: ids.map((id) => ({ id: Number(id), title: `Row ${id}` })) },
    changed_since: ids.map((id) => ({ id, fields: ['title'] })),
  })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  const shown = () => app.$('[data-changed-since]').textContent
  assert.doesNotMatch(shown(), /Row 6/)
  await app.click(app.$('[data-changed-since] button'))
  assert.match(shown(), /Row 6: title/)
  assert.ok(app.$('[data-changed-since] button') === null)
})

test('several changed records are named one by one', async () => {
  const row = m11Approval('a1', {
    target_ids: ['1', '2'], target_count: 2, diff_preview: { targets: [{ id: 1, title: 'One' }, { id: 2, title: 'Two' }] },
    changed_since: [{ id: '1', fields: ['title'] }, { id: '2', fields: ['title', 'status'] }],
  })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  assert.deepEqual([...app.$('[data-changed-since]').querySelectorAll('li')].map((item) => item.textContent), ['One: title', 'Two: title, status'])
})

test('a requester withdraws their request after one question, and stays on it', async () => {
  const row = m11Approval('a1', { can_withdraw: true, decision: { can_decide: false, reason: 'You asked for this.', reason_code: 'self' } })
  const withdrawn = { ...row, status: 'withdrawn', decision_kind: 'withdrawn', can_withdraw: false, decision: { can_decide: false, reason: null } }
  const posts = []
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(
    () => ({ body: { data: posts.length ? withdrawn : row, actors: m11Names } }), () => [row],
    (path) => { posts.push(path); return { body: { data: withdrawn, actors: m11Names } } },
  ))
  assert.equal(app.button('Approve and run'), undefined)
  await app.click(app.button('Withdraw request'))
  assert.match(app.$('[role=dialog]').textContent, /Withdraw this request\?Nobody will be able to approve it\./)
  assert.ok(app.$('[role=dialog] textarea') === null, 'it asks for no reason')
  await app.click(dialogButton(app, 'Cancel'))
  assert.deepEqual(posts, [])
  await app.click(app.button('Withdraw request'))
  await app.click(dialogButton(app, 'Withdraw request'))
  await sleep(200)
  assert.deepEqual(posts, ['/approvals/a1/withdraw'])
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a1')
  assert.match(detailOf(app).textContent, /Withdrawn\. This request can no longer be approved\./)
  assert.equal(app.button('Withdraw request'), undefined)

  // An import can't be asked for again from the same check.
  const commit = { ...row, action_name: '@import', target_ids: [], target_count: 0, diff_preview: null }
  const other = await mount('/approvals/a1', m11Schema(), requestsApi(() => ({ body: { data: commit, actors: m11Names } }), () => [commit]))
  await other.click(other.button('Withdraw request'))
  assert.match(other.$('[role=dialog]').textContent, /start again from the file/)
})

test('a request withdrawn from the list stays shown when Waiting drops it', async () => {
  const rows = ['a1', 'a2'].map((id) => m11Approval(id, { can_withdraw: true }))
  const withdrawn = { ...rows[0], status: 'withdrawn', decision_kind: 'withdrawn', can_withdraw: false, decision: { can_decide: false, reason: null } }
  let done = false
  const app = await mount('/approvals', m11Schema(), requestsApi(
    (id) => ({ body: { data: id === 'a2' ? rows[1] : done ? withdrawn : rows[0], actors: m11Names } }),
    () => (done ? [rows[1]] : rows),
    () => { done = true; return { body: { data: withdrawn, actors: m11Names } } },
  ))
  await app.click(app.button('Withdraw request'))
  await app.click(dialogButton(app, 'Withdraw request'))
  await sleep(300)
  assert.match(detailOf(app).querySelector('h2').textContent, /Story a1/)
  assert.match(detailOf(app).textContent, /Withdrawn\. This request can no longer be approved\./)
  assert.equal(app.button('Approve and run'), undefined, 'the shortcuts have nothing to act on')
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/a1')
})

test('a withdrawal stands when the reads after it lag behind', async () => {
  const row = m11Approval('a1', { can_withdraw: true })
  const withdrawn = { ...row, status: 'withdrawn', decision_kind: 'withdrawn', can_withdraw: false, decision: { can_decide: false, reason: null } }
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(
    () => ({ body: { data: row, actors: m11Names } }), () => [row], () => ({ body: { data: withdrawn, actors: m11Names } }),
  ))
  await app.click(app.button('Withdraw request'))
  await app.click(dialogButton(app, 'Withdraw request'))
  await sleep(300)
  assert.match(detailOf(app).textContent, /Withdrawn\. This request can no longer be approved\./)
  assert.doesNotMatch(detailOf(app).textContent, /wasn't withdrawn/)
  assert.equal(app.button('Withdraw request'), undefined)
  assert.equal(app.button('Approve and run'), undefined)
})

test('a withdrawal that lost to a decision shows the decision', async () => {
  const row = m11Approval('a1', { can_withdraw: true })
  const rejected = { ...row, status: 'rejected', decision_kind: 'rejected', decided_by_id: 'user:1', can_withdraw: false, decision: { can_decide: false, reason: null } }
  let lost = false
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(
    () => ({ body: { data: lost ? rejected : row, actors: m11Names } }), () => [lost ? rejected : row],
    () => { lost = true; return { status: 409, body: { error: { code: 'conflict', message: 'Already decided.' } } } },
  ))
  await app.click(app.button('Withdraw request'))
  await app.click(dialogButton(app, 'Withdraw request'))
  await sleep(300)
  assert.match(detailOf(app).textContent, /Rejected/)
  assert.doesNotMatch(detailOf(app).textContent, /wasn't withdrawn|Withdrawn/)
  assert.equal(app.button('Withdraw request'), undefined)
})

test('a withdrawal that failed says so', async () => {
  const row = m11Approval('a1', { can_withdraw: true })
  const app = await mount('/approvals/a1', m11Schema(), requestsApi(
    () => ({ body: { data: row, actors: m11Names } }), () => [row],
    () => ({ status: 503, body: { error: { code: 'busy', message: 'Try again.' } } }),
  ))
  assert.ok(app.button('Approve and run'), 'an approver who asked may do either')
  await app.click(app.button('Withdraw request'))
  await app.click(dialogButton(app, 'Withdraw request'))
  await sleep(200)
  assert.match(detailOf(app).textContent, /The request wasn't withdrawnTry again\./)
})

test('history filters withdrawn requests, and the audit log says who withdrew one', async () => {
  const row = m11Approval('a1', { status: 'withdrawn', decision_kind: 'withdrawn', decision: { can_decide: false, reason: null } })
  const app = await mount('/approvals?view=history&status=withdrawn', m11Schema(), requestsApi(() => ({ body: { data: row, actors: m11Names } }), () => [row]))
  assert.ok([...app.$('main select').options].some((option) => option.value === 'withdrawn' && option.textContent === 'Withdrawn'))
  assert.match(app.$('[aria-label=Requests]').textContent, /Withdrawn\. This request can no longer be approved\./)

  const rows = [auditRow({ id: 'e1', event: 'approval.withdrawn', action_name: 'publish' }), auditRow({ id: 'e2', event: 'approval.withdrawn', action_name: 'publish', outcome: 'denied' })]
  const log = await mount('/audit', m11Schema(), (method, path) => (path.startsWith('/audit') ? { body: { ...auditPage(rows), actors: m11Names } } : incidental(method, path)))
  assert.match(log.$('main').textContent, /moderator withdrew the request to run Publish/)
  assert.match(log.$('main').textContent, /moderator was refused withdrawing the request to run Publish/)
})

test('an action that needs approval takes a reason behind one quiet button, and links its request', async () => {
  const action = actionEntry({
    name: 'issue', label: 'Issue', description: '', side_effect: 'mutating', target: 'records', placement: ['detail'],
    approval: { by: ['admin'], ttl_seconds: 3600 }, input_schema: { type: 'object', properties: { reason: { type: 'string', title: 'Theirs' } } },
  })
  const free = actionEntry({ ...action, name: 'stamp', label: 'Stamp', approval: null })
  const schema = withAction(withAction(m10Manifest(), action), free)
  const app = await mount('/resources/articles/records/1', schema, (method, path) => {
    if (method === 'POST') return { status: 202, body: awaiting('ap-9') }
    if (path.startsWith('/resources/articles/records/1')) return { body: record({ id: 1, title: 'One' }, { actions: { ...RECORD_ACTIONS, issue: null, stamp: null } }) }
    return incidental(method, path)
  })
  const start = async (label) => {
    await app.click(app.$('main button[aria-label="More"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.trim().startsWith(label)))
  }
  await start('Stamp')
  assert.equal(dialogButton(app, 'Add a reason'), undefined, 'nothing waits, so nobody would read it')
  await app.click(dialogButton(app, 'Cancel'))

  await start('Issue')
  assert.ok(app.$('[role=dialog] [data-request-reason]') === null)
  await app.click(dialogButton(app, 'Add a reason'))
  // Characters are counted as the server counts them, and what was typed stays.
  const box = () => app.$('[role=dialog] [data-request-reason] textarea')
  await app.type(box(), '😀'.repeat(2_001))
  assert.match(app.$('[role=dialog] [data-request-reason]').textContent, /At most 2,000 characters\./)
  assert.ok(dialogButton(app, 'Request approval').disabled)
  await app.type(box(), `  ${'😀'.repeat(2_000)}  `)
  assert.ok(app.$('[role=dialog] [data-request-reason] [role=alert]') === null)
  assert.ok(!dialogButton(app, 'Request approval').disabled)
  await app.type(app.$('[role=dialog] [data-request-reason] textarea'), '  A customer asked. ')
  await app.click(dialogButton(app, 'Request approval'))
  await sleep(200)
  const [sent] = app.writes()
  assert.equal(sent.body.reason, 'A customer asked.')
  assert.equal(sent.body.input?.reason, undefined, 'the action\'s own input is its own')
  assert.ok(app.$('[role=dialog]') === null)
  await app.click(app.$$('button').find((found) => found.textContent.trim() === 'View request'))
  assert.equal(app.dom.window.location.pathname, '/admin/approvals/ap-9')
})

test('cancelling an action modal while files are still uploading aborts before sending the action POST', async () => {
  const uploads = m29Uploads()
  const app = await mount('/resources/articles', withAction(m10Manifest(), m29Import()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    const upload = uploads(method, path)
    if (upload) return { ...upload, delay: 250 }
    if (method === 'POST') return { body: completed({ message: 'Imported.' }) }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await m29OpenImport(app)
  await m29Choose(app, ['prices.csv'])
  dialogButton(app, 'Run import prices').click()
  await sleep(40)
  // While uploading, the file chip's Remove button is hidden/disabled.
  assert.equal(app.$('[data-action-files] button[aria-label="Remove prices.csv"]'), null, 'file cannot be removed while uploading')
  // Cancel mid-upload: modal closes immediately and no action POST fires when upload finishes.
  await app.click(dialogButton(app, 'Cancel'))
  assert.equal(app.$('[role=dialog]'), null)
  await sleep(350)
  assert.equal(app.writes().filter((w) => w.path.endsWith('/actions/import_prices')).length, 0, 'cancelled upload must never fire the action POST')
})

test('toast stack renders at the top edge so bottom save bars and modal footers stay unobstructed', async () => {
  const app = await mount('/runs/r44', m10Manifest(), (method, path) => {
    if (method === 'POST' && path === '/runs/r44/cancel') return { status: 409, body: { error: { code: 'conflict', message: 'Ended.' } } }
    if (path === '/runs/r44') return { body: { data: runView('r44'), actors: NO_ACTORS } }
    return { body: inbox() }
  })
  await app.click(app.button('Cancel run'))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((b) => b.textContent.trim() === 'Cancel run'))
  const region = app.$('[role=alert]').closest('[aria-live]')
  assert.match(region.className, /\btop-14\b/, 'toast region sits below the top bar, away from bottom save/submit controls')
  assert.doesNotMatch(region.className, /\bbottom-0\b/)
})

test('import runs omit 0 targets on the runs list and run detail page', async () => {
  const importRun = runView('imp-1', { action: '@import', action_label: 'Import', target_count: 0, status: 'succeeded', progress: { total: 2, done: 1, failed: 0, skipped: 1 } })
  const list = await mount('/runs', m10Manifest(), (_, path) =>
    path.startsWith('/runs') ? { body: { data: [importRun], page: 1, per_page: 25, has_more: false, actors: NO_ACTORS } } : { body: inbox() },
  )
  assert.doesNotMatch(list.$('tbody').textContent, /0 targets/)
  assert.match(list.$('tbody').textContent, /1 of 2 · 1 skipped/)
  const detail = await mount('/runs/imp-1', m10Manifest(), (_, path) =>
    path === '/runs/imp-1' ? { body: { data: importRun, actors: NO_ACTORS } } : { body: inbox() },
  )
  assert.doesNotMatch(detail.$('main').textContent, /0 targets/)
})
