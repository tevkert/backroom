// SPA tests: the panel's assistant (its button, its drawer, its answers) and its token.
import assert from 'node:assert/strict'
import { NO_ACTORS, answering, approvalView, inbox, incidental, mount, record, sleep, test } from './harness.mjs'
import { actionEntry, articleSchema, cacheApi, field, m11Names, csrfMismatch, manifest, ruBootstrap, ruCatalog, listPage, toastTexts, tokenRecord, waitFor, article } from './fixtures.mjs'

const LIMITS = { max_prompt_chars: 40, max_turns: 4, max_history_chars: 50, max_mode: 'full' }
const withAssistant = (schema = articleSchema(), limits = {}) => ({ ...schema, assistant: { ...LIMITS, ...limits } })

const START = { type: 'start', trace_id: 'abc', mode: 'full' }
const DONE = { type: 'done', reason: 'finished' }
const said = (delta) => ({ type: 'text', delta })
const called = (id, name) => ({ type: 'tool_call', id, name })
const ended = (id, name, extra = {}) => ({ type: 'tool_result', id, name, ok: true, changed: false, code: null, message: null, message_i18n: null, ...extra })
const waits = (extra = {}) => ({ type: 'approval', id: 'call-1', approval_id: 'ap 1', confirm: false, approver_roles: ['chief_editor'], tool: 'articles_action_publish', expires_at: '2026-01-02T00:00:00Z', ...extra })

const drawer = (app) => app.$('[role=dialog]')
const box = (app) => drawer(app).querySelector('textarea')
const button = (app, label) => [...drawer(app).querySelectorAll('button')].find((found) => (found.getAttribute('aria-label') ?? found.textContent) === label)
const alerts = (app) => [...drawer(app).querySelectorAll('[role=alert]')].map((alert) => alert.textContent)
const texts = (app, selector) => [...drawer(app).querySelectorAll(selector)].map((found) => found.textContent)
const posts = (app) => app.calls.filter((call) => call.path === '/assistant/messages').map((call) => call.body)
const reads = (app, path) => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith(path)).length

/** The panel with an assistant whose answers `next()` gives, its drawer open. */
async function chat(next, { path = '/', schema = withAssistant(), api = incidental, ...options } = {}) {
  const app = await mount(path, schema, (method, at, body) => (at === '/assistant/messages' ? next() : api(method, at, body)), options)
  // As a click does in a browser.
  app.$('[data-assistant]').focus()
  await app.click(app.$('[data-assistant]'))
  return app
}

async function write(app, text) {
  await app.type(box(app), text)
}

async function press(app, extra = {}) {
  box(app).dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true, ...extra }))
  await sleep(40)
}

async function ask(app, text) {
  await write(app, text)
  await press(app)
}

test('the assistant has a button only for someone who has it', async () => {
  const none = await mount('/', articleSchema(), incidental)
  assert.ok(!none.$('[data-assistant]'))
  const some = await mount('/', withAssistant(), incidental)
  assert.equal(some.$('[data-assistant]').getAttribute('aria-label'), 'Assistant')
  assert.ok(!drawer(some), 'nothing opens by itself')
})

test('an answer: its text, its calls, a refusal and a request that waits', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/resources/articles/records/7', api: (method, path) => (path === '/resources/articles/records/7' ? { body: { data: { id: 7, title: 'Hello' }, labels: {}, version: 'v1', actions: {} } } : incidental(method, path)) })
  assert.ok(app.dom.window.document.activeElement === box(app), 'the message box has the focus')
  await ask(app, 'Publish it')
  assert.deepEqual(posts(app), [{ prompt: 'Publish it', mode: 'standard', history: [], context: { resource: 'articles', record_id: '7' } }])
  const sent = app.headers.find((call) => call.path === '/assistant/messages').headers
  assert.equal(sent['Content-Type'], 'application/json')
  assert.equal(box(app).value, '')
  assert.ok(drawer(app).querySelector('[data-thinking]'))
  assert.equal(drawer(app).querySelector('[role=log]').getAttribute('aria-busy'), 'true')

  await answer.send(START, said('Let me '), said('**look**.'))
  assert.deepEqual(texts(app, '[data-answer]'), ['Let me look.'])
  assert.equal(drawer(app).querySelector('[data-answer] strong').textContent, 'look')
  await answer.send(called('call-1', 'articles_get'))
  assert.equal(texts(app, '[data-call=running]').length, 1)
  await answer.send(ended('call-1', 'articles_get'), called('call-2', 'articles_update'), ended('call-2', 'articles_update', { ok: false, code: 'forbidden', message: 'You may not do that.' }))
  assert.deepEqual(texts(app, '[data-call=done]'), ['articles_get'])
  assert.deepEqual(texts(app, '[data-call=refused]'), ['articles_updateYou may not do that.'])
  const inboxes = reads(app, '/inbox')
  await answer.send(called('call-3', 'articles_action_publish'), ended('call-3', 'articles_action_publish'), waits({ id: 'call-3' }), { type: 'stopped', reason: 'pending_approval', message: 'a request waits for a person’s decision.', message_i18n: null }, { type: 'done', reason: 'stopped' })
  await answer.end()
  const card = requestCard(app)
  assert.deepEqual(texts(app, '[data-call=waiting]'), ['articles_action_publish'])
  assert.deepEqual(texts(app, '[data-call=done]'), ['articles_get'])
  assert.match(card.textContent, /Publish → Article #1.*Waits for approval · to be decided by Admin/)
  assert.deepEqual(alerts(app), [], 'the card says why it stopped')
  assert.ok(reads(app, '/inbox') > inboxes, 'the count of what waits is read again')
  assert.equal(drawer(app).querySelector('[role=log]').getAttribute('aria-busy'), 'false')
  assert.match(app.$('[data-announcer]').textContent, /Let me \*\*look\*\*\./)
  assert.ok(!app.$('#root').contains(app.$('[data-announcer]')), 'the open drawer hides the page, not what is spoken')
  const link = card.querySelector('a')
  assert.match(link.getAttribute('href'), /\/approvals\/ap%201$/)
  await app.click(link)
  assert.ok(!drawer(app), 'the link closes the drawer')
})

test('a request the person confirms says so', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { api: (method, path) => (path.startsWith('/approvals/') ? { body: { data: approvalView({ confirm_by_id: 'user:1', approver_roles: [] }), actors: NO_ACTORS } } : incidental(method, path)) })
  await ask(app, 'Go')
  await answer.send(START, waits({ confirm: true, approver_roles: [] }), DONE)
  await answer.end()
  assert.match(requestCard(app).textContent, /Waits for you to confirm/)
  assert.match(app.$('[data-announcer]').textContent, /Waits for you to confirm/)
})

// ── A request decided in the conversation ────────────────────────────────────────────────────────

const requestCard = (app) => drawer(app).querySelector('[data-request]')
const cardButton = (app, label) => [...requestCard(app).querySelectorAll('button')].find((found) => found.textContent === label)
const cardButtons = (app) => [...requestCard(app).querySelectorAll('button')].map((found) => found.textContent)
const cardLinks = (app) => [...requestCard(app).querySelectorAll('a')].map((found) => [found.textContent, found.getAttribute('href')])
const statusLine = (app) => requestCard(app).querySelector('[data-request-status]').textContent
const decisions = (app) => app.calls.filter((call) => call.method === 'POST' && call.path.startsWith('/approvals/')).map((call) => [call.path, call.body])
const spoken = (app) => app.$('[data-announcer]').textContent

const asked = (extra = {}) => approvalView({
  id: 'a1', requested_by_id: 'agent:user:1/backroom.assistant', on_behalf_of: 'user:1', approver_roles: ['chief_editor'], target_ids: ['7'],
  diff_preview: { targets: [{ id: 7, title: 'Hello', status: 'draft' }], changes: [{ id: 7, fields: { status: { before: 'draft', after: 'published' } } }], changes_columns: ['status'] }, ...extra,
})
const personal = (extra = {}) => asked({ confirm_by_id: 'user:1', approver_roles: [], ...extra })
const over = (request, status, extra = {}) => ({ ...request, status, decision_kind: { executed: 'approved', approved: 'approved' }[status] ?? status, decided_at: '2026-01-01T00:01:00Z', decided_by_id: 'user:1', decision: { can_decide: false, reason: null }, ...extra })
const failure = (status, code, message) => ({ status, body: { error: { code, message } } })

/**
 * A conversation whose assistant asked for `state.request`. A read of it answers `state.request`
 * (or `state.read()`), a decision what `state.decide(choice)` does.
 */
async function askedFor(state, options = {}) {
  const answer = answering()
  const schema = articleSchema()
  schema.resources[0].title_field = 'title'
  const app = await chat(() => answer.reply, {
    schema: withAssistant(schema),
    ...options,
    api: (method, path, body) => {
      const choice = method === 'POST' && /^\/approvals\/a1\/(\w+)$/.exec(path)?.[1]
      if (choice) return state.decide(choice)
      if (method === 'GET' && path === '/approvals/a1') return state.read?.() ?? { body: { data: state.request, actors: m11Names } }
      return (options.api ?? incidental)(method, path, body)
    },
  })
  await ask(app, 'Publish it')
  await answer.send(START, called('call-1', 'articles_action_publish'), ended('call-1', 'articles_action_publish'), waits({ approval_id: 'a1', confirm: Boolean(state.request.confirm_by_id), approver_roles: state.request.approver_roles }), { type: 'done', reason: 'stopped' })
  await answer.end()
  return app
}
/** Decides `state.request` as `status`, and answers it. */
const becomes = (state, status, extra) => () => ({ body: { data: (state.request = over(state.request, status, extra)), actors: m11Names } })

test('the person confirms the assistant’s request in the conversation, once, and the page behind is read again', async () => {
  const state = { request: personal() }
  state.decide = () => ({ ...becomes(state, 'executed')(), delay: 80 })
  const app = await askedFor(state, { path: '/resources/articles' })
  assert.match(requestCard(app).textContent, /^Publish → HelloWaits for you to confirm/)
  assert.match(requestCard(app).querySelector('[data-request-plan]').textContent, /^StatusBefore: draft→ After: published$/i)
  assert.deepEqual(cardButtons(app), ['Confirm and run', 'Decline'])
  assert.deepEqual(cardLinks(app), [['View request', '/admin/approvals/a1']])
  const [lists, inboxes] = [reads(app, '/resources/articles'), reads(app, '/inbox')]
  const run = cardButton(app, 'Confirm and run')
  run.click()
  run.click()
  await sleep(20)
  assert.ok(cardButton(app, 'Confirm and run').disabled && cardButton(app, 'Decline').disabled)
  assert.equal(requestCard(app).getAttribute('aria-busy'), 'true')
  await waitFor(() => statusLine(app) === 'Confirmed · ran')
  assert.deepEqual(decisions(app), [['/approvals/a1/approve', {}]])
  assert.deepEqual(cardButtons(app), [])
  assert.deepEqual(texts(app, '[data-call=done]'), ['articles_action_publish'], 'its call no longer waits')
  assert.ok(await waitFor(() => reads(app, '/resources/articles') > lists && reads(app, '/inbox') > inboxes))
  assert.ok(await waitFor(() => spoken(app) === 'Confirmed · ran'))
  assert.ok(app.dom.window.document.activeElement === requestCard(app) || app.dom.window.document.activeElement === box(app), 'the focus stays in the drawer')
})

test('the person declines the assistant’s request at once', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'rejected')
  const app = await askedFor(state)
  cardButton(app, 'Decline').focus()
  await app.click(cardButton(app, 'Decline'))
  assert.deepEqual(decisions(app), [['/approvals/a1/reject', {}]])
  assert.equal(statusLine(app), 'Declined')
  assert.deepEqual(cardButtons(app), [])
  assert.deepEqual(texts(app, '[data-call=refused]'), ['articles_action_publish'])
  assert.ok(app.dom.window.document.activeElement === requestCard(app), 'the button is gone, the focus is not')
})

test('a call whose request nobody wanted isn’t shown as the panel’s refusal; one that could no longer run is', async () => {
  const icon = async (request) => {
    const found = drawer(await askedFor({ request })).querySelector('[data-call] [role=img]')
    return [found.getAttribute('aria-label'), /text-critical/.test(found.getAttribute('class'))]
  }
  assert.deepEqual(await icon(over(personal(), 'rejected')), ['Declined', false])
  assert.deepEqual(await icon(over(asked(), 'rejected')), ['Rejected', false])
  assert.deepEqual(await icon(over(asked(), 'withdrawn', { decided_by_id: null })), ['Withdrawn', false])
  assert.deepEqual(await icon(over(asked(), 'rejected', { decision_kind: 'refused' })), ['Refused', true])
  assert.deepEqual(await icon(over(asked(), 'failed')), ['Refused', true])
})

test('an answer of no in a request reads "No", under what the action calls it', async () => {
  const schema = articleSchema()
  schema.resources[0].title_field = 'title'
  schema.resources[0].fields.push(field('featured', { type: 'boolean' }, {}))
  schema.resources[0].actions.push(actionEntry({ name: 'publish', input_schema: { type: 'object', properties: { refund: { type: 'boolean', title: 'Approve the refund' }, silent: { type: 'boolean' } } } }))
  const request = asked({ input: { refund: false, silent: true }, diff_preview: { targets: [{ id: 7, title: 'Hello' }], changes: [{ id: 7, fields: { featured: { before: true, after: false } } }] } })
  const app = await askedFor({ request }, { schema: withAssistant(schema) })
  const plan = requestCard(app).querySelector('[data-request-plan]')
  assert.deepEqual([...plan.querySelectorAll('dt')].map((found) => found.textContent), ['featured', 'Approve the refund', 'Silent'])
  assert.deepEqual([...plan.querySelectorAll('dd')].map((found) => found.textContent), ['Before: Yes→ After: No', 'No', 'Yes'])
})

test('an approver approves or rejects the assistant’s request in the conversation', async () => {
  const state = { request: asked() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state)
  assert.equal(statusLine(app), 'Waits for approval · to be decided by Chief editor')
  assert.deepEqual(cardButtons(app), ['Approve and run', 'Reject'])
  await app.click(cardButton(app, 'Approve and run'))
  assert.deepEqual(decisions(app), [['/approvals/a1/approve', {}]])
  assert.equal(statusLine(app), 'Approved · ran')

  const other = { request: asked() }
  other.decide = becomes(other, 'rejected')
  const rejecting = await askedFor(other)
  await rejecting.click(cardButton(rejecting, 'Reject'))
  assert.deepEqual(decisions(rejecting), [['/approvals/a1/reject', {}]])
  assert.equal(statusLine(rejecting), 'Rejected')
})

test('someone who may not decide the assistant’s request reads why, and gets no buttons', async () => {
  for (const [reason_code, said] of [['self', 'You asked for this; another approver must decide.'], ['role', 'Needs Chief editor.'], ['read_only', "Read-only sessions can't decide."]]) {
    const app = await askedFor({ request: asked({ decision: { can_decide: false, reason: 'SERVER WORDS', reason_code } }) })
    assert.equal(statusLine(app), said)
    assert.deepEqual(cardButtons(app), [])
    assert.deepEqual(cardLinks(app), [['View request', '/admin/approvals/a1']])
  }
})

test('an approved request that runs in the background links its run', async () => {
  const state = { request: asked() }
  state.decide = becomes(state, 'approved', { run_id: 'r1', run: { id: 'r1', status: 'queued', progress: { total: 1, done: 0, failed: 0, skipped: 0 } } })
  const app = await askedFor(state)
  await app.click(cardButton(app, 'Approve and run'))
  assert.equal(statusLine(app), 'Approved · runs in the background')
  assert.deepEqual(cardLinks(app), [['View run', '/admin/runs/r1'], ['View request', '/admin/approvals/a1']])
  await app.click(requestCard(app).querySelector('a'))
  assert.ok(!drawer(app))
  assert.equal(app.dom.window.location.pathname, '/admin/runs/r1')
})

test('a request that can’t be undone runs only after its question', async () => {
  const state = { request: personal({ side_effect: 'destructive' }) }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state)
  assert.match(requestCard(app).textContent, /Can't be undone/)
  const question = () => app.$$('[role=dialog]')[1]
  const answer = (label) => app.click([...question().querySelectorAll('button')].find((found) => found.textContent === label))
  cardButton(app, 'Confirm and run').focus()
  await app.click(cardButton(app, 'Confirm and run'))
  assert.match(question().textContent, /Run Publish\?On Hello\. This can't be undone\./)
  await answer('Cancel')
  assert.deepEqual(decisions(app), [])
  assert.ok(app.dom.window.document.activeElement === cardButton(app, 'Confirm and run'))
  await app.click(cardButton(app, 'Confirm and run'))
  await answer('Confirm and run')
  assert.deepEqual(decisions(app), [['/approvals/a1/approve', {}]])
  assert.equal(statusLine(app), 'Confirmed · ran')
})

test('the question before a request that can’t be undone has the app’s own words too', async () => {
  const schema = articleSchema()
  schema.resources[0].title_field = 'title'
  schema.resources[0].actions.push(actionEntry({ name: 'publish', side_effect: 'destructive', confirm_text: 'The customer gets the money back.' }))
  const app = await askedFor({ request: personal({ side_effect: 'destructive' }) }, { schema: withAssistant(schema) })
  await app.click(cardButton(app, 'Confirm and run'))
  assert.match(app.$$('[role=dialog]')[1].textContent, /Run Publish\?On Hello\. This can't be undone\. The customer gets the money back\./)
})

test('a single-target confirmation card and dialog show key snapshot facts without doubling periods or warnings', async () => {
  const schema = articleSchema()
  schema.resources[0].title_field = 'title'
  schema.resources[0].fields.push(
    field('total_cents', { type: 'integer', title: 'Total' }, { display: { type: 'currency', code: 'EUR', minor_units: true }, show_in_list: true }),
    field('customer_email', { type: 'string', title: 'Customer', format: 'email' }, { display: { type: 'email' } }),
  )
  schema.resources[0].actions.push(actionEntry({
    name: 'publish',
    side_effect: 'destructive',
    confirm_text: "Refund this order? The customer gets the money back; this can't be undone.",
  }))
  const request = personal({
    side_effect: 'destructive',
    diff_preview: {
      targets: [{ id: 7, title: 'One of the mugs arrived cracked.', total_cents: 11580, customer_email: 'pia@example.net', status: 'shipped' }],
      changes: [{ id: 7, fields: { status: { before: 'shipped', after: 'refunded' } } }],
    },
  })
  const app = await askedFor({ request }, { schema: withAssistant(schema) })
  const target = requestCard(app).querySelector('[data-request-target]')
  assert.ok(target, 'single-target snapshot facts render on the card')
  assert.match(target.textContent, /Total:.*115\.80/)
  assert.match(target.textContent, /Customer:.*pia@example\.net/)
  await app.click(cardButton(app, 'Confirm and run'))
  const dialogText = app.$$('[role=dialog]')[1].textContent
  assert.match(dialogText, /On One of the mugs arrived cracked \(€115\.80, pia@example\.net\)\. Refund this order\?/)
  assert.ok(!dialogText.includes('..'), `must not double period: ${dialogText}`)
  assert.equal((dialogText.match(/can't be undone/gi) ?? []).length, 1, `must not repeat irreversible warning: ${dialogText}`)
})

test('a decision that fails says so and can be tried again; one that finds the request stale or decided says that', async () => {
  const state = { request: asked(), decide: () => failure(503, 'busy', 'The database is busy.') }
  const app = await askedFor(state)
  await app.click(cardButton(app, 'Approve and run'))
  assert.deepEqual(alerts(app), ["The decision didn't go throughThe database is busy."])
  assert.ok(!cardButton(app, 'Approve and run').disabled)
  state.decide = () => {
    becomes(state, 'stale')()
    return failure(409, 'stale', 'The target changed.')
  }
  await app.click(cardButton(app, 'Approve and run'))
  assert.deepEqual(alerts(app), [])
  assert.equal(statusLine(app), 'Stale')
  assert.match(requestCard(app).textContent, /Didn't run: the article changed after the request/)
  assert.deepEqual(cardButtons(app), [])

  const taken = { request: asked() }
  taken.decide = () => {
    becomes(taken, 'executed', { decided_by_id: 'user:2' })()
    return failure(409, 'conflict', 'Already decided.')
  }
  const late = await askedFor(taken)
  await late.click(cardButton(late, 'Approve and run'))
  assert.equal(statusLine(late), 'Ran · approved by Bob')
})

test('a request already over, expired or gone when its card reads it says so', async () => {
  const done = await askedFor({ request: over(personal(), 'executed') })
  assert.equal(statusLine(done), 'Confirmed · ran')
  const expired = await askedFor({ request: personal({ expires_at: '2026-01-02T00:00:00Z' }) })
  assert.equal(statusLine(expired), 'Expired')
  assert.deepEqual(cardButtons(expired), [])
  const gone = await askedFor({ request: personal(), read: () => failure(404, 'not_found', 'Not found.') })
  assert.equal(statusLine(gone), 'Request not found')
  assert.deepEqual([...cardButtons(gone), ...cardLinks(gone)], [])
  const failed = await askedFor({ request: personal(), read: () => failure(503, 'busy', 'Busy.') })
  assert.match(requestCard(failed).textContent, /^articles_action_publishWaits for you to confirm/)
  assert.deepEqual(cardButtons(failed), ['Retry'], 'nothing is decided unread')
  assert.match(requestCard(failed).textContent, /Couldn't check this request/)
  assert.equal(cardLinks(failed).length, 1)
})

test('a request that expires on the screen stops being decidable', async () => {
  const state = { request: personal({ expires_at: new Date(Date.now() + 1500).toISOString() }) }
  const app = await askedFor(state)
  assert.equal(cardButtons(app).length, 2)
  assert.ok(await waitFor(() => statusLine(app) === 'Expired', 3000))
  assert.deepEqual(cardButtons(app), [])
})

test('a card shows three lines of what a request does, what it was given among them, and what changed since', async () => {
  const fields = { title: { before: 'Hello', after: '<b>Bye</b>' }, status: { before: 'draft', after: 'published' } }
  const app = await askedFor({ request: asked({ input: { status: 'published', note: 'soon', copies: 3 }, diff_preview: { targets: [{ id: 7, title: 'Hello' }], changes: [{ id: 7, fields }] }, changed_since: [{ id: '7', fields: ['title'] }] }) })
  const plan = requestCard(app).querySelector('[data-request-plan]')
  assert.deepEqual([...plan.querySelectorAll('dt')].map((found) => found.textContent), ['title', 'Status', 'Note'])
  assert.match(plan.textContent, /<b>Bye<\/b>.*\+ 1 more$/)
  assert.match(requestCard(app).querySelector('[data-changed-since]').textContent, /Changed since it was requested: title\./)
  assert.equal(cardButtons(app).length, 2)
})

test('an old read never brings back a decided request, and the outcome outlives the closed drawer', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state)
  // As a replica that lags behind: every read from here on still says it waits, and the one sent
  // before the decision lands after it.
  const waiting = state.request
  let delay = 500
  state.read = () => {
    const reply = { body: { data: waiting, actors: m11Names }, delay }
    delay = 0
    return reply
  }
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:written'))
  await app.click(cardButton(app, 'Confirm and run'))
  assert.equal(statusLine(app), 'Confirmed · ran')
  await sleep(400)
  assert.equal(statusLine(app), 'Confirmed · ran')
  await app.click(button(app, 'Close'))
  const before = reads(app, '/approvals/a1')
  await app.click(app.$('[data-assistant]'))
  assert.equal(statusLine(app), 'Confirmed · ran')
  assert.equal(reads(app, '/approvals/a1'), before, 'what is over isn’t read again')
})

test('a read or a decision that lands after another identity took over tells it nothing', async () => {
  for (const deciding of [false, true]) {
    const state = { request: personal() }
    state.decide = () => ({ ...becomes(state, 'executed')(), delay: 150 })
    const app = await askedFor(state)
    if (deciding) cardButton(app, 'Confirm and run').click()
    else {
      state.read = () => ({ body: { data: state.request, actors: m11Names }, delay: 150 })
      app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:written'))
    }
    await sleep(20)
    cacheApi(app).forgetAll()
    await sleep(400)
    assert.ok(!requestCard(app))
    assert.doesNotMatch(app.dom.window.document.body.textContent, /Hello|Confirmed · ran/)
  }
})

test('a card’s read is given up with its drawer', async () => {
  const state = { request: personal() }
  const app = await askedFor(state)
  state.read = () => ({ body: { data: state.request, actors: m11Names }, delay: 200 })
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:written'))
  await sleep(20)
  const { signal } = app.signals.findLast((call) => call.path === '/approvals/a1')
  assert.ok(!signal.aborted)
  await app.click(button(app, 'Close'))
  assert.ok(signal.aborted)
})

test('a decision in the drawer reaches the Approvals page behind it', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state, { path: '/approvals', api: (method, path) => (path.startsWith('/approvals?') ? { body: { data: state.request.status === 'pending' ? [state.request] : [], actors: m11Names } } : incidental(method, path)) })
  assert.match(app.$('main').textContent, /Publish → Hello/)
  await app.click(cardButton(app, 'Confirm and run'))
  assert.ok(await waitFor(() => /All caught up/.test(app.$('main').textContent)))
  assert.doesNotMatch(app.$('main').textContent, /Confirm and run/)
})

const held = () => {
  let release
  const until = new Promise((resolve) => { release = resolve })
  return { until, release }
}
const reopen = (app) => app.click(app.$('[data-assistant]'))
const close = (app) => app.click(button(app, 'Close'))
const enabled = (app) => [...requestCard(app).querySelectorAll('button')].filter((found) => !found.disabled).map((found) => found.textContent)
/** Holds the replies a test wants late: `gate.until` is awaited before the window's `fetch` answers. */
const gated = (app, matches, gate) => {
  const { fetch } = app.dom.window
  const late = async (url, init) => {
    const reply = await fetch(url, init)
    if (matches(url.replace('/admin/api/v2', ''), init?.method ?? 'GET')) await gate.until
    return reply
  }
  app.dom.window.fetch = late
  globalThis.fetch = late
}

test('a refused prompt takes back only itself: a decision made meanwhile stays, whichever ends first', async () => {
  const refusals = {
    refused: () => failure(503, 'unavailable', 'Away.'),
    offline: () => { throw new TypeError('Failed to fetch') },
  }
  for (const [kind, refuse] of Object.entries(refusals)) {
    for (const first of ['decision', 'refusal']) {
      const state = { request: personal() }
      state.decide = becomes(state, 'executed')
      const app = await askedFor(state)
      const [prompt, decision] = [held(), held()]
      gated(app, (path, method) => method === 'POST' && path.startsWith('/approvals/'), decision)
      const { fetch } = app.dom.window
      const asking = async (url, init) => {
        if (!url.endsWith('/assistant/messages')) return fetch(url, init)
        await prompt.until
        if (kind === 'offline') return refuse()
        const { status, body } = refuse()
        return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } })
      }
      app.dom.window.fetch = asking
      globalThis.fetch = asking
      await ask(app, 'And then?')
      cardButton(app, 'Confirm and run').click()
      await sleep(20)
      for (const gate of first === 'decision' ? [decision, prompt] : [prompt, decision]) {
        gate.release()
        await sleep(80)
      }
      const at = `${kind}, the ${first} first`
      assert.equal(statusLine(app), 'Confirmed · ran', at)
      assert.deepEqual(cardButtons(app), [], at)
      assert.equal(requestCard(app).getAttribute('aria-busy'), 'false', at)
      assert.deepEqual(texts(app, '[data-prompt]'), ['Publish it'], at)
      assert.equal(box(app).value, 'And then?', at)
    }
  }
})

test('the question before a request that can’t be undone goes with the person it was asked of', async () => {
  const state = { request: personal({ side_effect: 'destructive' }) }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state)
  await app.click(cardButton(app, 'Confirm and run'))
  assert.match(app.$$('[role=dialog]')[1].textContent, /Run Publish\?On Hello/)
  cacheApi(app).forgetAll()
  await sleep(60)
  assert.equal(app.$$('[role=dialog]').length, 1)
  assert.doesNotMatch(app.dom.window.document.body.textContent, /Run Publish|Hello/)
  assert.deepEqual(decisions(app), [])
})

test('a read from before a decision never gives back a right the decision found gone', async () => {
  const state = { request: asked() }
  const app = await askedFor(state)
  const old = state.request
  let delay = 500
  state.read = () => {
    const reply = { body: { data: delay ? old : state.request, actors: m11Names }, delay }
    delay = 0
    return reply
  }
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:written'))
  state.decide = () => {
    state.request = asked({ decision: { can_decide: false, reason: 'SERVER WORDS', reason_code: 'role' } })
    return failure(403, 'forbidden', 'Not any more.')
  }
  await app.click(cardButton(app, 'Approve and run'))
  assert.equal(statusLine(app), 'Needs Chief editor.')
  await sleep(500)
  assert.equal(statusLine(app), 'Needs Chief editor.')
  assert.deepEqual(cardButtons(app), [])

  // The same for an older "no such request" that lands last.
  const gone = { request: asked() }
  const other = await askedFor(gone)
  let late = true
  gone.read = () => {
    if (!late) return { body: { data: gone.request, actors: m11Names } }
    late = false
    return { ...failure(404, 'not_found', 'Not found.'), delay: 500 }
  }
  gone.decide = () => failure(503, 'busy', 'Busy.')
  other.dom.window.dispatchEvent(new other.dom.window.Event('backroom:written'))
  await other.click(cardButton(other, 'Approve and run'))
  await sleep(500)
  assert.deepEqual(cardButtons(other), ['Approve and run', 'Reject'])
})

test('a card back on the screen is decided only once the panel confirmed it, and a failed check can be retried', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state)
  assert.deepEqual(enabled(app), ['Confirm and run', 'Decline'])
  await close(app)
  state.read = () => ({ body: { data: state.request, actors: m11Names }, delay: 450 })
  await reopen(app)
  assert.match(requestCard(app).textContent, /^Publish → Hello/, 'what it says stays')
  assert.deepEqual(enabled(app), [])
  cardButton(app, 'Confirm and run').click()
  assert.deepEqual(decisions(app), [])
  assert.ok(await waitFor(() => enabled(app).length === 2))

  await close(app)
  state.read = () => failure(503, 'busy', 'Busy.')
  await reopen(app)
  assert.match(requestCard(app).textContent, /Couldn't check this request/)
  assert.deepEqual(enabled(app), ['Retry'])
  state.read = undefined
  cardButton(app, 'Retry').focus()
  await app.click(cardButton(app, 'Retry'))
  assert.deepEqual(enabled(app), ['Confirm and run', 'Decline'])
  assert.doesNotMatch(requestCard(app).textContent, /Couldn't check/)
  assert.ok(app.dom.window.document.activeElement === requestCard(app))
})

test('a decision that ends behind the closed drawer confirms nothing for the card that comes back', async () => {
  // Reopened after the decision ended, and while it is still on its way.
  for (const pause of [700, 0]) {
    const state = { request: personal() }
    const waiting = state.request
    const app = await askedFor(state)
    let gets = 0
    state.decide = () => failure(503, 'busy', 'Busy.')
    // The decision's own read says it still waits; the reopened card's, later, that it ran.
    state.read = () => (gets++ === 0 ? { body: { data: waiting, actors: m11Names }, delay: 600 } : { body: { data: over(waiting, 'executed'), actors: m11Names }, delay: 700 })
    cardButton(app, 'Confirm and run').click()
    await sleep(30)
    await close(app)
    await sleep(pause)
    await reopen(app)
    for (let waited = 0; statusLine(app) !== 'Confirmed · ran'; waited += 25) {
      assert.deepEqual(enabled(app), [], `after ${waited} ms`)
      assert.ok(waited < 3000)
      await sleep(25)
    }
    assert.equal(gets, 2)
    assert.equal(decisions(app).length, 1)
  }
})

test('of two requests by the same tool, deciding one leaves the other’s call waiting', async () => {
  const requests = { a1: personal(), a2: personal({ id: 'a2' }) }
  const answer = answering()
  const app = await chat(() => answer.reply, { api: (method, path) => {
    const [, id, choice] = /^\/approvals\/(a\d)(?:\/(\w+))?$/.exec(path) ?? []
    if (!id) return incidental(method, path)
    if (choice) requests[id] = over(requests[id], choice === 'approve' ? 'executed' : 'rejected')
    return { body: { data: requests[id], actors: m11Names } }
  } })
  await ask(app, 'Publish both')
  const tool = 'articles_action_publish'
  await answer.send(START, called('call-1', tool), called('call-2', tool), ended('call-1', tool), waits({ id: 'call-1', approval_id: 'a1', confirm: true }), ended('call-2', tool), waits({ id: 'call-2', approval_id: 'a2', confirm: true }), DONE)
  await answer.end()
  const calls = () => [...drawer(app).querySelectorAll('[data-call]')].map((found) => found.dataset.call)
  const press = (id, label) => app.click([...drawer(app).querySelectorAll(`[data-request=${id}] button`)].find((found) => found.textContent === label))
  assert.deepEqual(calls(), ['waiting', 'waiting'])
  await press('a2', 'Confirm and run')
  assert.deepEqual(calls(), ['waiting', 'done'])
  await press('a1', 'Decline')
  assert.deepEqual(calls(), ['refused', 'done'])
})

test('a decided request stays on the Approvals page when reading it again fails', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state, { path: '/approvals/a1', api: (method, path) => (path.startsWith('/approvals?') ? { body: { data: [], actors: m11Names } } : incidental(method, path)) })
  let gets = 0
  // The decision's own read, then the page's.
  state.read = () => (gets++ === 0 ? { body: { data: state.request, actors: m11Names } } : failure(503, 'busy', 'Busy.'))
  await app.click(cardButton(app, 'Confirm and run'))
  assert.ok(gets > 1, 'the page read it again')
  assert.match(app.$('[aria-label=Request]').textContent, /Ran · approved by Ada Admin/)
  assert.doesNotMatch(app.$('main').textContent, /Request not found/)

  const unknown = await mount('/approvals/a1', articleSchema(), (method, path) => (path === '/approvals/a1' ? failure(503, 'busy', 'Busy.') : incidental(method, path)))
  assert.match(unknown.$('main').textContent, /Request not found/)
})

test('a decision nobody can confirm is checked before another', async () => {
  const state = { request: personal(), decide: () => failure(503, 'busy', 'The database is busy.') }
  const app = await askedFor(state)
  state.read = () => failure(503, 'busy', 'Busy.')
  await app.click(cardButton(app, 'Confirm and run'))
  assert.match(alerts(app).join(), /The database is busy\./)
  assert.deepEqual(enabled(app), ['Retry'])
  state.read = undefined
  await app.click(cardButton(app, 'Retry'))
  assert.deepEqual(alerts(app), [])
  assert.deepEqual(enabled(app), ['Confirm and run', 'Decline'])
})

test('a decision on the Approvals page reaches the conversation, read again or not', async () => {
  const state = { request: personal() }
  state.decide = becomes(state, 'executed')
  const app = await askedFor(state, { api: (method, path) => (path.startsWith('/approvals?') ? { body: { data: state.request.status === 'pending' ? [state.request] : [], actors: m11Names } } : incidental(method, path)) })
  await app.click(requestCard(app).querySelector('a'))
  assert.ok(!drawer(app))
  await app.click(app.button('Confirm and run'))
  const before = reads(app, '/approvals/a1')
  state.read = () => failure(503, 'busy', 'Busy.')
  await reopen(app)
  assert.equal(statusLine(app), 'Confirmed · ran')
  assert.deepEqual(cardButtons(app), [])
  assert.deepEqual(texts(app, '[data-call=done]'), ['articles_action_publish'])
  assert.equal(reads(app, '/approvals/a1'), before)
})

test('what an agent proposes is only read: no image loads, and nothing in it is a link or a button', async () => {
  const shown = { image: ['image_url', {}], site: ['url', { link_label: 'Our site' }], mail: ['email', { copyable: true }], cover: [null, {}] }
  const schema = articleSchema()
  schema.resources[0].title_field = 'title'
  for (const [name, [type, hints]] of Object.entries(shown)) schema.resources[0].fields.push(field(name, { type: 'string' }, { kind: type ? 'string' : 'file', ...(type ? { display: { type } } : { file: { accept: ['image/*'], extensions: ['png'], image: true, max_size: 1000, public: false } }), hints }))
  const url = 'https://evil.test/pixel.png'
  const values = { image: { before: null, after: url }, site: { before: url, after: 'https://evil.test/x' }, mail: { before: null, after: 'a@evil.test' }, cover: { before: null, after: { name: 'cover.png', type: 'image/png', size: 3, url } }, status: { before: 'draft', after: '[REDACTED]' } }
  const names = Object.keys(values)
  // A card shows three lines, so each value has its turn.
  for (const some of [names.slice(0, 3), names.slice(3)]) {
    const app = await askedFor({ request: asked({ diff_preview: { targets: [{ id: 7, title: 'Hello' }], changes: [{ id: 7, fields: Object.fromEntries(some.map((name) => [name, values[name]])) }] } }) }, { schema: withAssistant(schema) })
    const plan = requestCard(app).querySelector('[data-request-plan]')
    assert.equal(plan.querySelectorAll('dd').length, some.length)
    assert.equal(plan.querySelectorAll('img, a, button').length, 0)
    assert.match(plan.textContent, some.includes('image') ? /evil\.test\/pixel\.png.*evil\.test\/x.*a@evil\.test/ : /cover\.png.*Draft.*Hidden/i)
  }
})

test('a drawer’s outcome shows on the Approvals page even while its reads lag behind', async () => {
  for (const path of ['/approvals', '/approvals/a1']) {
    const state = { request: personal() }
    const waiting = state.request
    state.read = () => ({ body: { data: waiting, actors: m11Names } })
    state.decide = becomes(state, 'executed')
    const app = await askedFor(state, { path, api: (method, at) => (at.startsWith('/approvals?') ? { body: { data: [waiting], actors: m11Names } } : incidental(method, at)) })
    assert.ok(app.button('Confirm and run'))
    await app.click(cardButton(app, 'Confirm and run'))
    assert.equal(statusLine(app), 'Confirmed · ran')
    assert.match(app.$('[aria-label=Request]').textContent, /Ran · approved by Ada Admin/)
    assert.equal(app.button('Confirm and run'), undefined, path)
  }
})

test('a decision that lands in another session asks nothing more', async () => {
  for (const refusedLate of [false, true]) {
    const state = { request: personal() }
    state.decide = () => ({ ...(refusedLate ? failure(503, 'busy', 'Busy.') : becomes(state, 'executed')()), delay: 200 })
    const app = await askedFor(state)
    cardButton(app, 'Confirm and run').click()
    await sleep(20)
    cacheApi(app).forgetAll()
    await sleep(120)
    const before = app.calls.length
    await sleep(300)
    assert.deepEqual(app.calls.slice(before).map((call) => call.path), [])
  }
})

test('a decision in the drawer reads the record and the inbox once, a failed one too', async () => {
  for (const [decide, said] of [[(state) => becomes(state, 'executed')(), 'Confirmed · ran'], [() => failure(503, 'busy', 'Busy.'), 'Waits for you to confirm']]) {
    const state = { request: personal() }
    state.decide = () => decide(state)
    const app = await askedFor(state, { path: '/resources/articles/records/7', api: (method, path) => (path === '/resources/articles/records/7' ? { body: record({ id: 7, title: 'Hello' }) } : path === '/inbox' ? { body: inbox({ approvals_waiting: 1 }) } : incidental(method, path)) })
    const before = [reads(app, '/resources/articles/records/7'), reads(app, '/inbox')]
    await app.click(cardButton(app, 'Confirm and run'))
    await sleep(200)
    assert.equal(statusLine(app), said)
    assert.deepEqual([reads(app, '/resources/articles/records/7') - before[0], reads(app, '/inbox') - before[1]], [1, 1], said)
  }
})

test('a masked title or a withheld key never stands for a record', async () => {
  const card = async (extra) => requestCard(await askedFor({ request: asked(extra) }))
  const masked = await card({ diff_preview: { targets: [{ id: 7, title: '[REDACTED]' }], changes: [{ id: 7, fields: { status: { before: 'draft', after: 'published' } } }] } })
  assert.match(masked.textContent, /^Publish → Article #7/)
  const single = await card({ target_ids: [], diff_preview: { targets: [{ title: '[REDACTED]' }] } })
  assert.match(single.textContent, /^Publish → ArticleWaits/)
  const fields = { status: { before: 'draft', after: 'published' } }
  const several = { target_ids: [], target_count: 2, diff_preview: { targets: [{ title: 'One' }, { title: 'Two' }], changes: [{ fields }, { fields }] } }
  const withheld = await card(several)
  assert.deepEqual([...withheld.querySelectorAll('dt')].map((found) => found.textContent), ['Article 1 of 2: Status', 'Article 2 of 2: Status'])
  // The snapshot's key is a number, a change's may be text.
  const named = await card({ target_ids: ['7', '8'], target_count: 2, diff_preview: { targets: [{ id: 7, title: 'Seven' }, { id: 8, title: '[REDACTED]' }], changes: [{ id: '7', fields }, { id: 8, fields }] } })
  assert.deepEqual([...named.querySelectorAll('dt')].map((found) => found.textContent), ['Seven: Status', '#8: Status'])

  const page = await mount('/approvals/a1', articleSchema(), (method, path) => (path === '/approvals/a1' ? { body: { data: asked(several), actors: m11Names } } : incidental(method, path)))
  assert.match(page.$('[aria-label=Request]').textContent, /Article 1 of 2.*Article 2 of 2/)
  assert.doesNotMatch(page.$('[aria-label=Request]').textContent, /undefined/)
})

test('a long old value leaves the new one its own room, and each is named to a screen reader', async () => {
  const app = await askedFor({ request: asked({ diff_preview: { targets: [{ id: 7, title: 'Hello' }], changes: [{ id: 7, fields: { title: { before: 'old '.repeat(100), after: 'New' } } }] } }) })
  const [before, after] = ['[data-before]', '[data-after]'].map((part) => requestCard(app).querySelector(part))
  assert.ok(!before.contains(after) && before.parentElement === after.parentElement)
  assert.match(before.className, /\bmax-w-2\/5\b.*\btruncate\b/)
  assert.ok(!before.closest('[class*=line-clamp]'), 'no shared limit cuts both')
  assert.match(after.className, /\bline-clamp-2\b/)
  assert.deepEqual([before, after].map((part) => part.querySelector('.sr-only').textContent.trim()), ['Before:', 'After:'])
})

test('the panel is read again after a change, and only then', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/resources/articles' })
  await ask(app, 'Rename it')
  const before = reads(app, '/resources/articles')
  await answer.send(START, called('call-1', 'articles_list'), ended('call-1', 'articles_list'), called('call-2', 'articles_action_publish'), ended('call-2', 'articles_action_publish'), waits())
  await sleep(100)
  assert.equal(reads(app, '/resources/articles'), before)
  await answer.send(called('call-3', 'articles_update'), ended('call-3', 'articles_update', { changed: true }))
  await waitFor(() => reads(app, '/resources/articles') > before)
  await answer.send(DONE)
  await answer.end()
})

test('Enter sends, Shift+Enter and an input method do not, and one answer runs at a time', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await press(app)
  await write(app, 'Hello')
  await press(app, { shiftKey: true })
  await press(app, { isComposing: true })
  assert.equal(posts(app).length, 0)
  await press(app)
  await write(app, 'And')
  await press(app)
  assert.equal(posts(app).length, 1)
  assert.equal(box(app).value, 'And', 'what is typed meanwhile stays')
  await answer.send(START, DONE)
  await answer.end()
  await write(app, 'x'.repeat(41))
  await press(app)
  assert.equal(posts(app).length, 1)
  assert.deepEqual(alerts(app), ['At most 40 characters.'])
  assert.ok(button(app, 'Send').disabled)
})

test('Stop ends the answer and says what may have happened', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/resources/articles' })
  await ask(app, 'Go')
  await answer.send(START, called('call-1', 'articles_update'))
  const before = reads(app, '/resources/articles')
  await app.click(button(app, 'Stop'))
  assert.ok(answer.left(), 'the connection is closed')
  assert.equal(texts(app, '[data-call=lost]').length, 1)
  assert.deepEqual(alerts(app), ['You stopped the answer. What was already done stays.'])
  await waitFor(() => reads(app, '/resources/articles') > before)
  assert.ok(button(app, 'Send'))
})

test('Stop pressed from the keyboard leaves the focus in the drawer', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START)
  button(app, 'Stop').focus()
  await app.click(button(app, 'Stop'))
  assert.ok(app.dom.window.document.activeElement === box(app))
})

test('a call still open when the answer fails may have done its work', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/resources/articles' })
  await ask(app, 'Go')
  await answer.send(START, called('call-1', 'articles_update'))
  const before = reads(app, '/resources/articles')
  await answer.send({ type: 'error', code: 'timeout', message: 'It took too long.', message_i18n: null }, { type: 'done', reason: 'error' })
  await answer.end()
  assert.equal(texts(app, '[data-call=lost]').length, 1)
  assert.equal(texts(app, '[data-call=running]').length, 0)
  await waitFor(() => reads(app, '/resources/articles') > before)
  assert.deepEqual(alerts(app), ['It took too long.'])
  assert.equal(app.$('[data-announcer]').textContent, '', 'it isn’t said to be done')
})

test('an answer cut off, stopped, failed or out of steps says so', async () => {
  const answers = [answering(), answering(), answering(), answering(), answering()]
  let at = 0
  const app = await chat(() => answers[at++].reply)
  const restart = () => app.click(button(app, 'New conversation'))
  await ask(app, 'One')
  await answers[0].send(START, said('I will'))
  await answers[0].end()
  assert.match(alerts(app).join(), /connection was lost/)
  await restart()
  assert.deepEqual(texts(app, '[data-prompt], [data-answer]'), [])

  await ask(app, 'Two')
  await answers[1].send(START, { type: 'stopped', reason: 'guardrail', message: 'Too many changes.', message_i18n: null }, { type: 'done', reason: 'stopped' })
  await answers[1].end()
  assert.deepEqual(alerts(app), ['The assistant was stopped: Too many changes.'])
  await restart()

  await ask(app, 'Three')
  await answers[2].send(START, { type: 'error', code: 'timeout', message: 'It took too long.', message_i18n: null }, { type: 'done', reason: 'error' })
  await answers[2].end()
  assert.deepEqual(alerts(app), ['It took too long.'])
  await restart()

  await ask(app, 'Four')
  await answers[3].send(START, { type: 'done', reason: 'max_steps' })
  await answers[3].end()
  assert.match(alerts(app).join(), /only so many steps/)
  await restart()

  await ask(app, 'Five')
  await answers[4].send(START, said('Half of'), { type: 'done', reason: 'incomplete' })
  await answers[4].end()
  assert.match(alerts(app).join(), /isn't complete/)
  assert.deepEqual(texts(app, '[data-answer]'), ['Half of'])
})

test('an event nobody can read ends the answer', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('I will'))
  await answer.text('event: text\ndata: {"type"\n\n')
  await waitFor(() => alerts(app).length > 0)
  assert.match(alerts(app).join(), /connection was lost/)
  assert.ok(answer.left(), 'the provider isn’t paid for the rest')
})

test('events split anywhere are read whole', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  const raw = `:\n\nevent: start\ndata: ${JSON.stringify(START)}\n\nevent: text\ndata: ${JSON.stringify(said('one\n\ntwo'))}\n\nevent: done\ndata: ${JSON.stringify(DONE)}\n\n`
  for (let from = 0; from < raw.length; from += 37) await answer.text(raw.slice(from, from + 37))
  await answer.end()
  assert.deepEqual(texts(app, '[data-answer] p'), ['one', 'two'])
  assert.deepEqual(alerts(app), [])
})

test('letters split between chunks and other line ends are read whole', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  const raw = [START, said('Статья 📰'), DONE].map((event) => `event: ${event.type}\r\ndata: ${JSON.stringify(event)}\r\n\r\n`).join('')
  const bytes = new TextEncoder().encode(raw)
  const letter = new TextEncoder().encode(raw.slice(0, raw.indexOf('С'))).length
  const cuts = [0, letter + 1, letter + 3, bytes.length - 3, bytes.length - 1, bytes.length]
  for (let at = 1; at < cuts.length; at++) await answer.text(bytes.slice(cuts[at - 1], cuts[at]))
  assert.deepEqual(texts(app, '[data-answer]'), ['Статья 📰'])
  await answer.end()
  assert.deepEqual(alerts(app), [])
})

test('a prompt over a limit says which', async () => {
  const app = await chat(() => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { history: ['At most 20 earlier messages.'] } } } }), { path: `/resources/articles/records/${'k'.repeat(129)}` })
  await ask(app, 'Hello')
  await sleep(60)
  assert.deepEqual(alerts(app), ['At most 20 earlier messages.'])
  assert.deepEqual(posts(app)[0].context, { resource: 'articles' }, 'an id too long to send is left out')
})

test('a refused prompt stays in the box, with the reason', async () => {
  const error = (status, code, message, extra = {}) => ({ status, body: { error: { code, message, ...extra } } })
  const replies = [
    error(403, 'forbidden', 'The assistant is paused.'),
    error(409, 'conflict', 'Still working.'),
    error(429, 'budget_exceeded', "You've sent as many messages as an hour allows. Try again in 1 min.", { budget: 'assistant_prompts', limit: 30, retry_after: 60 }),
    error(503, 'unavailable', 'The provider can’t be reached.'),
    csrfMismatch,
  ]
  let at = 0
  const app = await chat(() => replies[at++])
  for (const expected of ['The assistant is paused.', 'Still working.', "You've sent as many messages as an hour allows. Try again in 1 min.", 'The provider can’t be reached.', 'This page has expired. Reload it and try again.']) {
    if (!box(app).value) await write(app, 'Hello')
    await press(app)
    await sleep(60)
    assert.deepEqual(alerts(app), [expected])
    assert.equal(box(app).value, 'Hello')
    assert.deepEqual(texts(app, '[data-prompt]'), [])
  }
  assert.equal(app.dom.window.__backroomReloads ?? 0, 0)
  assert.ok(app.$('[data-assistant]'), 'nobody is signed out')
})

test('the assistant of another identity reloads the page', async () => {
  const app = await chat(() => ({ status: 409, body: { error: { code: 'identity_changed', message: 'Changed.' } } }))
  await ask(app, 'Hello')
  await sleep(60)
  assert.equal(app.dom.window.__backroomReloads, 1)
  assert.deepEqual(texts(app, '[data-prompt]'), [])
})

test('the conversation goes with the next prompt, within the limits, and only as text', async () => {
  const answers = [answering(), answering(), answering(), answering()]
  let at = 0
  const app = await chat(() => answers[at++].reply)
  const exchange = async (prompt, ...events) => {
    await ask(app, prompt)
    const answer = answers[at - 1]
    await answer.send(START, ...events, DONE)
    await answer.end()
  }
  await exchange('First question', said('First answer'), called('call-1', 'articles_get'), ended('call-1', 'articles_get'), said('and more'))
  await exchange('Second', said('Second answer'))
  assert.deepEqual(posts(app)[1].history, [{ role: 'user', text: 'First question' }, { role: 'assistant', text: 'First answer\n\nand more' }])
  await exchange('Third')
  // 50 characters hold all but the first question, and an answer doesn't come first.
  assert.deepEqual(posts(app)[2].history, [{ role: 'user', text: 'Second' }, { role: 'assistant', text: 'Second answer' }])
  await exchange('Fourth')
  assert.deepEqual(posts(app)[3].history, [{ role: 'user', text: 'Second' }, { role: 'assistant', text: 'Second answer' }, { role: 'user', text: 'Third' }])
})

test('the conversation and an answer outlive the closed drawer and a change of page, not another identity', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('Working'))
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(40)
  assert.ok(!drawer(app))
  assert.ok(app.dom.window.document.activeElement === app.$('[data-assistant]'), 'the focus returns to the button')
  assert.equal(app.$('[data-assistant]').getAttribute('aria-label'), 'Assistant (working)')
  await app.click(app.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles'))
  await answer.send(said(' on'), DONE)
  await answer.end()
  assert.equal(app.$('[data-assistant]').getAttribute('aria-label'), 'Assistant')
  await app.click(app.$('[data-assistant]'))
  assert.deepEqual(texts(app, '[data-prompt], [data-answer]'), ['Go', 'Working on'])

  cacheApi(app).forgetAll()
  await sleep(40)
  assert.deepEqual(texts(app, '[data-prompt], [data-answer]'), [])
})

test('a link in an answer is only text', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('See [the **report**](https://evil.test/x) and ![a](https://evil.test/i.png) or [https://a.test](https://a.test)'), DONE)
  await answer.end()
  const shown = drawer(app).querySelector('[data-answer]')
  assert.equal(shown.querySelectorAll('a, img').length, 0)
  assert.equal(shown.textContent, 'See the report (https://evil.test/x) and a (https://evil.test/i.png) or https://a.test')
})

test('a table in an answer is a table, and a link in it is only text', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('Two are low:\n\n| Product | Stock |\n|---|--:|\n| [Mug](https://evil.test/x) | 3 |\n'), said('| Tote | 12 |\n'), DONE)
  await answer.end()
  const shown = drawer(app).querySelector('[data-answer]')
  assert.deepEqual([...shown.querySelectorAll('tr')].map((row) => [...row.children].map((cell) => cell.textContent)), [['Product', 'Stock'], ['Mug (https://evil.test/x)', '3'], ['Tote', '12']])
  assert.equal(shown.querySelectorAll('a').length, 0)
  assert.doesNotMatch(shown.textContent, /\|/)
})

test('the assistant speaks the viewer’s language', async () => {
  const catalog = ruCatalog()
  Object.assign(catalog.strings, { 'assistant.timeout': 'Слишком долго.', 'assistant.busy': 'Ещё отвечает.' })
  const answer = answering()
  const replies = [{ status: 409, body: { error: { code: 'conflict', message: 'Busy.', key: 'assistant.busy', params: {} } } }, answer.reply]
  const app = await chat(() => replies.shift(), { bootstrap: ruBootstrap, api: (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : incidental(method, path)) })
  await ask(app, 'Go')
  await sleep(40)
  assert.deepEqual(alerts(app), ['Ещё отвечает.'])
  await press(app)
  await answer.send(START, { type: 'error', code: 'timeout', message: 'Too long.', message_i18n: { key: 'assistant.timeout', params: {} } }, { type: 'done', reason: 'error' })
  await answer.end()
  assert.deepEqual(alerts(app), ['Слишком долго.'])
})

test('an assistant’s token: an administrator turns it off and on, its person only sees it', async () => {
  let token = tokenRecord({ id: 'as', name: 'Assistant', managed: true, on_behalf_of: 'user:2', actor_id: 'agent:user:2/backroom.assistant', access_mode: 'full' })
  const api = (method, path) => {
    if (path === '/tokens/as' && method === 'DELETE') {
      token = { ...token, revoked_at: '2026-01-02T00:00:00Z' }
      return { body: { data: token } }
    }
    if (path === '/tokens/as/restore') {
      token = { ...token, revoked_at: null }
      return { body: { data: token } }
    }
    if (path === '/tokens') return { body: { data: [token], actors: { ...NO_ACTORS, human: { 'user:2': 'Ada' } } } }
    return incidental(method, path)
  }
  const act = (app, label) => app.click(app.$$('tbody button').find((found) => found.textContent === label))
  const app = await mount('/tokens', manifest({ fields: [] }), api)
  await act(app, 'Turn off')
  assert.match(drawer(app).textContent, /Turn off the assistant of Ada\?/)
  await app.click(button(app, 'Turn off'))
  assert.match(toastTexts(app).join(), /Assistant turned off/)
  assert.match(app.$('tbody').textContent, /Off/)
  await act(app, 'Turn on')
  assert.match(toastTexts(app).join(), /Assistant turned on/)
  assert.deepEqual(app.calls.filter((call) => call.method !== 'GET').map((call) => `${call.method} ${call.path}`), ['DELETE /tokens/as', 'POST /tokens/as/restore'])

  const own = withAssistant(manifest({ fields: [], actor: { id: 'user:2', roles: ['editor'], is_admin: false, can_manage_tokens: false } }))
  const person = await mount('/tokens', own, api)
  assert.match(person.$('tbody').textContent, /Assistant/)
  assert.deepEqual(person.$$('tbody button').map((found) => found.textContent), [])
})

test('an answer that fails before a word of its calls has the page read again', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/resources/articles' })
  await ask(app, 'Go')
  await answer.send(START)
  const before = reads(app, '/resources/articles')
  await answer.send({ type: 'error', code: 'timeout', message: 'It took too long.', message_i18n: null }, { type: 'done', reason: 'error' })
  await answer.end()
  assert.ok(await waitFor(() => reads(app, '/resources/articles') > before))
})

test('the line about a cut answer outlives the page’s own denied read and a change after it', async () => {
  const answer = answering()
  let denied = false
  const app = await chat(() => answer.reply, { path: '/resources/articles', schema: withAssistant(articleSchema()), api: (method, path) =>
    path.startsWith('/resources/articles?') ? (denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : listPage([article()])) : incidental(method, path) })
  await ask(app, 'Go')
  await answer.send(START, called('call-1', 'articles_create'))
  assert.match(app.$('main').textContent, /Hello/)
  denied = true
  const { __backroomCache: cache } = app.dom.window
  const before = cache.currentGeneration()
  void cache.invalidate({ kind: 'list', resource: 'articles' })
  await waitFor(() => alerts(app).length)
  await sleep(150)
  assert.equal(cache.currentGeneration(), before + 1, 'one denial moves the panel on once')
  cache.setRevision('"other"')
  await sleep(50)
  assert.equal(alerts(app).filter((text) => /The connection was lost/.test(text)).length, 1)
})

test('an answer cut off by a change of rights says so, and another session hears nothing', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, called('call-1', 'articles_create'))
  const { window } = app.dom
  window.__backroomCache.setRevision('"other"')
  await waitFor(() => /The connection was lost before the answer was complete/.test(drawer(app).textContent))
  assert.doesNotMatch(drawer(app).textContent, /articles_create|Go/, 'nothing read under the old rights stays')
  window.__backroomCache.setSession('another')
  await waitFor(() => !/The connection was lost/.test(drawer(app)?.textContent ?? ''))
})

test('a sign-out leaves nothing of the conversation', async () => {
  const answer = answering()
  let signedOut = false
  const app = await chat(() => (signedOut ? { status: 401, body: { error: { code: 'unauthenticated', message: 'Unauthenticated.' } } } : answer.reply))
  await ask(app, 'Go')
  await answer.send(START, said('Something private'), DONE)
  await answer.end()
  assert.ok(await waitFor(() => /private/.test(app.$('[data-announcer]').textContent)))
  signedOut = true
  await ask(app, 'More')
  assert.ok(await waitFor(() => !drawer(app)), 'the panel is gone')
  assert.doesNotMatch(app.dom.window.document.body.textContent, /private|More/)
})

test('another identity gets neither the conversation nor the draft', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('Something private'), DONE)
  await answer.end()
  await write(app, 'Half a thought')
  assert.equal(box(app).value, 'Half a thought')
  cacheApi(app).forgetAll()
  assert.ok(await waitFor(() => box(app)?.value === ''), 'the message box is empty')
  assert.deepEqual(texts(app, '[data-prompt], [data-answer]'), [])
})

test('a new conversation keeps the keyboard in the message box', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  await ask(app, 'Go')
  await answer.send(START, said('Done.'), DONE)
  await answer.end()
  const again = button(app, 'New conversation')
  again.focus()
  await app.click(again)
  assert.deepEqual(texts(app, '[data-prompt], [data-answer]'), [])
  assert.ok(app.dom.window.document.activeElement === box(app))
})

test('a prompt has an open Tokens page read again: the assistant is a token too', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { path: '/tokens', api: (method, path) => (path.startsWith('/tokens') ? { body: { data: [], actors: NO_ACTORS } } : incidental(method, path)) })
  const before = reads(app, '/tokens')
  await ask(app, 'Go')
  await answer.send(START, said('Hello.'), DONE)
  await answer.end()
  assert.ok(await waitFor(() => reads(app, '/tokens') > before))
})

test('a refused prompt has it read again too: the token was made before', async () => {
  const app = await chat(() => ({ status: 503, body: { error: { code: 'unavailable', message: 'The AI provider can’t be reached.' } } }), { path: '/tokens', api: (method, path) => (path.startsWith('/tokens') ? { body: { data: [], actors: NO_ACTORS } } : incidental(method, path)) })
  const before = reads(app, '/tokens')
  await ask(app, 'Go')
  assert.ok(await waitFor(() => reads(app, '/tokens') > before))
  assert.equal(box(app).value, 'Go', 'the prompt can be sent again')
})

const modeButton = (app) => drawer(app).querySelector('[data-mode]')
const modeItems = (app) => app.$$('[role=menuitemradio]')

test('the person chooses how much the assistant may do, up to the panel’s mode, and it is remembered', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply)
  assert.equal(modeButton(app).textContent, 'Standard')
  assert.equal(modeButton(app).getAttribute('aria-label'), 'What it may do: Standard')
  await app.click(modeButton(app))
  assert.deepEqual(modeItems(app).map((item) => [item.textContent, item.getAttribute('aria-checked')]), [
    ['Read onlyLooks things up and changes nothing.', 'false'],
    ['StandardChanges things at once, and asks you before anything that can\'t be undone.', 'true'],
    ["FullDoes everything you may do at once. Actions that require someone else's approval still wait.", 'false'],
  ])
  await app.click(modeItems(app)[2])
  assert.equal(modeButton(app).textContent, 'Full')
  await ask(app, 'Go')
  assert.equal(posts(app)[0].mode, 'full')
  assert.ok(modeButton(app).disabled, 'an answer keeps the mode it began with')
  await answer.send(START, DONE)
  await answer.end()
  assert.ok(!modeButton(app).disabled)

  const stored = Object.entries({ ...app.dom.window.localStorage }).filter(([key]) => key.includes('assistant:mode'))
  assert.equal(stored.length, 1)
  assert.equal(stored[0][1], 'full')
  const before = (window) => window.localStorage.setItem(...stored[0])
  const again = await chat(() => assert.fail('nothing is sent'), { before })
  assert.equal(modeButton(again).textContent, 'Full')
  // The panel allows less by now.
  const narrow = await chat(() => assert.fail('nothing is sent'), { before, schema: withAssistant(articleSchema(), { max_mode: 'standard' }) })
  assert.equal(modeButton(narrow).textContent, 'Standard')
  await narrow.click(modeButton(narrow))
  assert.equal(modeItems(narrow).length, 2)
  // Escape closes the menu, and only then the drawer.
  const escape = () => narrow.dom.window.document.activeElement.dispatchEvent(new narrow.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  escape()
  await waitFor(() => modeItems(narrow).length === 0)
  assert.ok(drawer(narrow))
  escape()
  await waitFor(() => !drawer(narrow))
})

test('a mode this browser kept that is no longer one falls back to Standard', async () => {
  const seed = await chat(() => assert.fail('nothing is sent'))
  await seed.click(modeButton(seed))
  await seed.click(modeItems(seed)[0])
  const [key] = Object.keys({ ...seed.dom.window.localStorage }).filter((name) => name.includes('assistant:mode'))
  for (const old of ['supervised', 'auto', '']) {
    const answer = answering()
    const app = await chat(() => answer.reply, { before: (window) => window.localStorage.setItem(key, old) })
    assert.equal(modeButton(app).textContent, 'Standard', old)
    await ask(app, 'Go')
    assert.equal(posts(app)[0].mode, 'standard', old)
    await answer.send({ ...START, mode: 'standard' }, DONE)
    await answer.end()
  }
})

test('a limit that holds the assistant below the choice is told once', async () => {
  let answer = answering()
  const app = await chat(() => answer.reply)
  const held = () => drawer(app).textContent.split('It works in “Read only” for now').length - 1
  await app.click(modeButton(app))
  await app.click(modeItems(app)[2])
  for (const _ of [1, 2]) {
    await ask(app, 'Go')
    await answer.send({ ...START, mode: 'read_only' }, DONE)
    await answer.end()
    assert.equal(held(), 1)
    answer = answering()
  }
})

test('Escape closes a header menu and the search opened over it together', async () => {
  const app = await chat(() => assert.fail('nothing is sent'))
  const { document, KeyboardEvent } = app.dom.window
  const key = (init) => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }))
  key({ key: 'Escape' })
  await waitFor(() => !drawer(app))
  await app.click(app.$('[aria-haspopup=menu]'))
  await waitFor(() => app.$('[role=menu]'))
  key({ key: 'k', ctrlKey: true })
  await waitFor(() => app.$('[role=dialog]'))
  key({ key: 'Escape' })
  await waitFor(() => !app.$('[role=dialog]') && !app.$('[role=menu]'))
})

test('an assistant that may only read offers no choice', async () => {
  const answer = answering()
  const app = await chat(() => answer.reply, { schema: withAssistant(articleSchema(), { max_mode: 'read_only' }) })
  assert.ok(!modeButton(app))
  await ask(app, 'Go')
  assert.equal(posts(app)[0].mode, 'read_only')
})

test('without the app’s own words an empty conversation says nothing', async () => {
  const app = await chat(() => assert.fail('nothing is sent'))
  assert.equal(drawer(app).querySelector('h2').textContent, 'Assistant')
  assert.equal(drawer(app).querySelector('[data-welcome]').textContent, '')
})

test('the app names the assistant, welcomes the person and offers prompts', async () => {
  const words = { name: 'Shop helper', welcome: 'Hi!\nAsk away.', suggestions: ['What waits?', 'Publish it'] }
  const answer = answering()
  const app = await chat(() => answer.reply, { schema: withAssistant(articleSchema(), words) })
  assert.equal(app.$('[data-assistant]').getAttribute('aria-label'), 'Shop helper')
  assert.equal(drawer(app).querySelector('h2').textContent, 'Shop helper')
  assert.equal(drawer(app).querySelector('[data-welcome] p').textContent, 'Hi!\nAsk away.')
  await write(app, 'Mine')
  await app.click(button(app, 'What waits?'))
  assert.deepEqual(posts(app).map((body) => body.prompt), ['What waits?'])
  assert.equal(app.$('[data-assistant]').getAttribute('aria-label'), 'Shop helper (working)')
  assert.ok(!drawer(app).querySelector('[data-welcome]'))
  assert.equal(box(app).value, 'Mine', 'what was typed stays')
  assert.ok(app.dom.window.document.activeElement === box(app))
  await answer.send(START, said('Nothing.'), DONE)
  await answer.end()
  await app.click(button(app, 'New conversation'))
  assert.ok(button(app, 'Publish it'), 'offered again')
})

test('a refused suggestion is offered again, not left in the box', async () => {
  const app = await chat(() => ({ status: 429, body: { error: { code: 'rate_limited', message: 'Too many.' } } }), { schema: withAssistant(articleSchema(), { suggestions: ['What waits?'] }) })
  await app.click(button(app, 'What waits?'))
  await sleep(60)
  assert.match(drawer(app).textContent, /Too many\./)
  assert.ok(button(app, 'What waits?'))
  assert.equal(box(app).value, '')
})

test('its words are in the viewer’s language, and so is the prompt they send', async () => {
  const catalog = ruCatalog()
  catalog.app = { ...catalog.app, 'Shop helper': 'Помощник магазина', 'What waits?': 'Что ждёт?' }
  const answer = answering()
  const app = await chat(() => answer.reply, { schema: withAssistant(articleSchema(), { name: 'Shop helper', suggestions: ['What waits?'] }), bootstrap: ruBootstrap, api: (method, path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : incidental(method, path)) })
  assert.equal(drawer(app).querySelector('h2').textContent, 'Помощник магазина')
  await app.click(button(app, 'Что ждёт?'))
  assert.equal(posts(app)[0].prompt, 'Что ждёт?')
})

test('a confirmed request is carried in the next prompt’s history', async () => {
  const answers = [answering(), answering()]
  let at = 0
  let row = approvalView({ id: 'a1', action_name: 'delete', target_ids: ['302'], target_count: 1, confirm_by_id: 'user:1', approver_roles: [], decision: { can_decide: true, reason: null } })
  const app = await chat(() => answers[at++].reply, {
    schema: withAssistant(articleSchema(), { max_history_chars: 200 }),
    api: (method, path) => {
      if (method === 'GET' && path === '/approvals/a1') return { body: { data: row, actors: NO_ACTORS } }
      if (method === 'POST' && path === '/approvals/a1/approve') {
        row = { ...row, status: 'executed', decision_kind: 'approved', decided_by_id: 'user:1', decision: { can_decide: false, reason: null } }
        return { body: { data: row, actors: NO_ACTORS } }
      }
      return incidental(method, path)
    },
  })
  await ask(app, 'Delete the latest post')
  await answers[0].send(
    START,
    called('c1', 'articles_delete'),
    ended('c1', 'articles_delete'),
    waits({ id: 'c1', approval_id: 'a1', tool: 'articles_delete', confirm: true, approver_roles: [] }),
    { type: 'done', reason: 'stopped' },
  )
  await answers[0].end()
  await waitFor(() => button(app, 'Confirm and run') && !button(app, 'Confirm and run').disabled)
  await app.click(button(app, 'Confirm and run'))
  await waitFor(() => drawer(app).textContent.includes('Confirmed · ran'))

  await ask(app, 'Is it deleted?')
  assert.deepEqual(posts(app)[1].history, [
    { role: 'user', text: 'Delete the latest post' },
    { role: 'assistant', text: 'articles_delete (#302): confirmed and ran' },
  ])
  await answers[1].send(START, said('Yes, it was deleted.'), DONE)
  await answers[1].end()
})
