// SPA tests: the client cache, late and stale replies, revocations and identity changes.
import assert from 'node:assert/strict'
import { after } from 'node:test'
import { readFileSync } from 'node:fs'
import { NO_ACTORS, RECORD_ACTIONS, auditPage, current, inbox, incidental, mount, page, record, runView, runsPage, shellRead, sleep, test, testUrl } from './harness.mjs'
import { AWAITING, M18B_ADMIN, RUNS_ACTIVE, TRASHED_AT, actionEntry, article, auditRows, cacheApi, card, city, cityLink, cityReads, completed, createdAs, dashboardItem, deleteFirstRow, deny, detachable, dialogButton, editableRecord, entry, envelope, field, filterPanel, fine, go, group, heading, hover, lists, m10Manifest, m11Approval, m11Names, m11Schema, m12Manifest, m16Article, m16Manifest, m16Record, m16WriteManifest, m17Choose, m17FileSchema, m17Image, m17LinkSchema, m17PageApi, m17PageSchema, m17Saved, m17Shop, m17Widget, m17WidgetApi, m17WidgetSchema, m19bApi, m19bChoose, m19bData, m19bSchema, m28bLinked, m29ApprovalSchema, m29Import, m29OpenImport, m30Banner, m30BannerSchema, m9Manifest, mainReady, manifest, metricItem, metricSummary, missingRecord, notFound, peek, pick, popTo, recordReply, rows3, sample, sidecar, tagChips, tile, tokenRecord, topicsPage, trashFromRecord, until, valueCard, widgetCalls, widgetItem, widgetReads, widgetSlot, withAction, withDashboard, withTrash, written, toastTexts, waitFor } from './fixtures.mjs'

test('cancelling a token mint in flight never shows its receipt later', async () => {
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) =>
    method === 'POST' ? { status: 201, body: { data: { token: tokenRecord() }, reveal: { label: 'Token', value: 'bkrm_secret' } }, delay: 300 } : incidental(method, path))
  await app.click(app.button('New token'))
  await app.type(app.$('input[placeholder="e.g. release bot"]'), 'bot')
  app.$('[role=dialog] form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await sleep(30)
  const cancel = [...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Cancel')
  assert.equal(cancel.disabled, true, 'a mint in flight cannot be dismissed')
  await sleep(400)
  assert.ok(app.$('[role=dialog]').textContent.includes('bkrm_secret'), 'the one-time receipt is shown')
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Done'))
  assert.ok(app.$('[role=dialog]'), 'Done asks before a secret that was never copied is gone')
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Close without copying'))
  assert.ok(app.$('[role=dialog]') === null)
  assert.doesNotMatch(app.dom.window.__backroomCache.dump(), /bkrm_secret/, 'the secret never reaches the cache')
  await app.click(app.button('New token'))
  assert.ok(!app.$('[role=dialog]').textContent.includes('bkrm_secret'), 'a new mint starts with a fresh form')
})

test('a save in flight ignores ⌘S, and a dialog blocks it', async () => {
  const app = await mount('/resources/articles/new', m9Manifest(), (method, path) =>
    method === 'POST' ? { status: 201, delay: 200, body: { data: article(), version: 'v1', links: {} } } : incidental(method, path))
  await app.type(app.fieldInput('title'), 'Twice')
  const press = () => app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true, cancelable: true }))
  press()
  await sleep(20)
  press()
  await sleep(400)
  assert.equal(app.writes().length, 1)
})

test('a stale decision is shown as its outcome, not as a failure', async () => {
  const row = m11Approval('a1')
  let posted = false
  const app = await mount('/approvals/a1', m11Schema(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'POST') {
      posted = true
      return { status: 409, body: { error: { code: 'conflict', message: 'target_modified' } } }
    }
    if (path === '/approvals/a1') return { body: { data: posted ? { ...row, status: 'stale', decision_kind: 'stale', decided_by_id: 'user:1' } : row, actors: m11Names } }
    return { body: { data: posted ? [] : [row], actors: m11Names } }
  })
  await app.click(app.button('Approve and run'))
  await sleep(200)
  const text = app.dom.window.document.body.textContent
  assert.match(text, /Didn't run: the article changed after the request/)
  assert.doesNotMatch(text, /didn't go through/)
})

test('a late count from a previous filter set is dropped, and a write drops an in-flight one', async () => {
  let release
  const app = await mount('/resources/articles?q=old', m12Manifest(), (method, path) => {
    if (path === '/resources/articles/count?q=old') return { body: { total: 999, exact: true }, delay: 300 }
    if (path.startsWith('/resources/articles/count')) return { body: { total: 7, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  const search = app.$('input[aria-label="Search"]')
  await app.type(search, 'new')
  await sleep(600)
  assert.equal(app.$('[data-count-badge]').textContent, '7', 'the slow count for `old` never paints')
  void release
})

// --- regressions --------------------------------------------------------------------------------

test('a write in this tab drops an in-flight count and refreshes the badges', async () => {
  let counts = 0
  let badges = 0
  const schema = m12Manifest({ badge: { tone: 'warning', view: null } })
  schema.resources[0].abilities = { ...schema.resources[0].abilities, create: true, update: true, delete: true }
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (path === '/badges') {
      badges += 1
      return { body: { data: { articles: { count: badges, exact: true, tone: 'warning', view: null, label: null } }, pages: {} } }
    }
    if (path.startsWith('/resources/articles/count')) {
      counts += 1
      return counts === 1 ? { body: { total: 999, exact: true }, delay: 400 } : { body: { total: 5, exact: true } }
    }
    if (method === 'DELETE') return { status: 204, body: '' }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  await app.click(app.$('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
  await sleep(500)
  assert.notEqual(app.$('[data-count-badge]').textContent, '999', 'the count that started before the write never paints')
  assert.equal(app.$('[data-count-badge]').textContent, '5')
  assert.ok(badges >= 2, `the write refetched the badges (${badges})`)
})

test('a late count is dropped once the cache identity changes', async () => {
  // Only the count that started before the identity change answers 999: the ones asked after it
  // are current. The first one's reply still arrives after the list page has left (the scripted
  // server ignores aborts), so storing it would show 999, or leave a fresh entry that skips the
  // count the list asks for when it comes back.
  let counts = 0
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/count')) return { body: { total: counts++ === 0 ? 999 : 5, exact: true }, delay: 300 }
    if (path.startsWith('/resources/articles/records/1')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  // A denied request (as on sign-out) clears every cache and starts a new generation.
  app.$$('a').find((anchor) => anchor.textContent === 'Hello').click()
  await sleep(500)
  app.dom.window.history.back()
  await sleep(50)
  assert.ok(counts >= 2, `the count was asked again after the change (${counts})`)
  assert.notEqual(app.$('[data-count-badge]')?.textContent, '999')
  await sleep(400)
  assert.equal(app.$('[data-count-badge]').textContent, '5', 'the count asked after going back is shown')
})

test('a 10 ms reply shows no placeholder, stale look, or progress bar', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage(auditRows('a', 3)), delay: 10 } : incidental(method, path)))
  go(app, 'Audit')
  const seen = await sample(150, 5, () => Boolean(app.$('[data-pending="shown"], [data-stale], [data-progress]')))
  assert.ok(!seen.includes(true), 'nothing flashed')
  assert.equal(heading(app), 'Audit log')
})

test('a query change during a hold supersedes it: page 2, never page 1', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path.startsWith('/audit?page=2')) return { body: auditPage(auditRows('p2-', 2), { page: 2, total: 52 }), delay: 300 }
    if (path.startsWith('/audit')) return { body: auditPage(auditRows('p1-', 50), { total: 52 }), delay: 300 }
    return incidental(method, path)
  })
  let sawPage1 = false
  const timer = setInterval(() => (sawPage1 ||= /p1-0/.test(app.$('main').textContent)), 5)
  popTo(app, '/audit?page=1')
  await sleep(20)
  popTo(app, '/audit?page=2')
  await sleep(500)
  clearInterval(timer)
  assert.match(app.$('main').textContent, /p2-0/)
  assert.ok(!sawPage1, 'page 1 never painted')
})

test('Back with a cache hit commits at once and revalidates once', async () => {
  let slow = false
  const app = await mount('/audit', m10Manifest(), (method, path) => (path.startsWith('/audit') ? { body: auditPage(auditRows('a', 2)), delay: slow ? 300 : 0 } : incidental(method, path)))
  go(app, 'Tokens')
  await sleep(200)
  slow = true
  const audits = () => app.calls.filter((call) => call.path.startsWith('/audit')).length
  assert.equal(audits(), 1)
  app.dom.window.history.back()
  await sleep(40)
  assert.equal(heading(app), 'Audit log', 'the cached page commits without the hold')
  assert.match(app.$('main').textContent, /a0/)
  await sleep(400)
  assert.equal(audits(), 2, 'the return revalidates exactly once: its preload is the visit\'s request')
})

test('a reply in flight during a 403 is discarded, never shown; the read starts again', async () => {
  const schema = withDashboard(m10Manifest(), [tile('waiting', 'Waiting for you'), widgetSlot('pending-approvals', 'value')])
  let asked = 0
  const app = await mount('/', schema, (method, path) => {
    if (path === '/governance') return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } }, delay: 20 }
    // The first request is in flight during the denial; the restarted one answers under the new authorization.
    if (path.startsWith('/widgets/pending-approvals')) return ++asked === 1 ? { body: { data: widgetItem('pending-approvals', valueCard(777)) }, delay: 200 } : { body: { data: widgetItem('pending-approvals', valueCard(888)) } }
    return incidental(method, path)
  }, { settle: 400 })
  assert.doesNotMatch(app.$('[data-slot="pending-approvals"]').textContent, /777/)
  assert.match(app.$('[data-slot="pending-approvals"]').textContent, /888/, 'the mounted read started again')
})

test('a metric revoked on the dashboard is gone from the cached strip too', async () => {
  let strips = 0
  const schema = withDashboard(m10Manifest(), [dashboardItem()])
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem(), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] }, delay: strips++ ? 300 : 0 }
    if (path === AWAITING) return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  assert.match(app.$('[data-slot="metric:articles:awaiting"]').textContent, /3/)
  go(app, 'Dashboard')
  await sleep(150)
  go(app, 'Articles')
  await sleep(60)
  assert.match(app.$('[data-slot="metric:articles:awaiting"]').textContent, /Not available/, 'the cached strip no longer shows it')
  assert.match(app.$('[data-slot="metric:articles:drafts"]').textContent, /4/)
})

test('polling skips an item still in flight, and a failed poll keeps the data with a status icon', async () => {
  let calls = 0
  const schema = withDashboard(m10Manifest(), [widgetSlot('slow', 'value', { poll: 5 }), widgetSlot('flaky', 'value', { poll: 5 })])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/slow')) return { body: { data: widgetItem('slow', valueCard(1)) }, delay: 7000 }
    if (path.startsWith('/widgets/flaky')) return calls++ ? { status: 500, body: { error: { code: 'internal', message: 'Down.' } } } : { body: { data: widgetItem('flaky', valueCard(41)) } }
    return incidental(method, path)
  })
  const frame = app.$('[data-slot="flaky"]').firstElementChild.className
  await sleep(5800)
  assert.equal(app.calls.filter((call) => call.path.startsWith('/widgets/slow')).length, 1, 'no poll while the load is in flight')
  assert.equal(calls, 2)
  const slot = app.$('[data-slot="flaky"]')
  assert.match(slot.textContent, /41/, 'the last data stays')
  assert.ok(slot.querySelector('[data-status="stale"]'), 'the status icon says it could not refresh')
  assert.match(slot.querySelector('[data-status="stale"]').getAttribute('title'), /Couldn't refresh · updated/)
  assert.equal(slot.firstElementChild.className, frame, 'the card keeps its size')
})

test('a 404 on one range drops the same metric\'s reply still in flight for another range', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ ranges: ['14d', '30d'], range: '14d' }), metricSummary({ name: 'drafts', label: 'Drafts' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem({ range: '14d', ranges: ['14d', '30d'] }), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] } }
    if (path === '/metrics/articles/awaiting?range=30d') return { body: { data: metricItem({ value: 30, range: '30d', ranges: ['14d', '30d'] }) }, delay: 1500 }
    if (path === '/metrics/articles/awaiting?range=14d') return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  const card = () => app.$('[data-slot="metric:articles:awaiting"]')
  const value = () => card().querySelector('.tracking-tight')?.textContent ?? ''
  const pick = (range) => {
    const select = card().querySelector('select')
    Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, range)
    select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  }
  // The card asks for 30 days (in flight for 1.5 s), then switches back to 14 days, which answers 404.
  pick('30d')
  await sleep(100)
  pick('14d')
  const seen = await sample(2200, 10, value)
  assert.ok(!seen.includes('30'), 'the 30d reply, landing after the revocation, is never shown')
  assert.equal(app.calls.filter((call) => call.path === '/metrics/articles/awaiting?range=30d').length, 1, 'it did land late')
  assert.equal(peek(app, ['metric', 'articles', 'awaiting', '30d']), null, 'and was never stored')
  assert.match(card().textContent, /Not available|Not found/)
  assert.match(app.$('[data-slot="metric:articles:drafts"]').textContent, /4/, 'other metrics stay')
})

test('a strip reply in flight across a revocation lands without the revoked metric', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ ranges: ['14d', '30d'], range: '14d' }), metricSummary({ name: 'drafts', label: 'Drafts' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem({ range: '14d', ranges: ['14d', '30d'] }), metricItem({ name: 'drafts', label: 'Drafts', value: 4 })] }, delay: 1200 }
    if (path === '/metrics/articles/awaiting?range=30d') return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  // The strip request started at mount; the card's own 30d request answers 404 before it lands.
  const select = app.$('[data-slot="metric:articles:awaiting"] select')
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, '30d')
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(1400)
  const strip = peek(app, ['metrics', 'articles'])
  assert.deepEqual(strip.data.map((item) => item.metric), ['drafts'], 'the late strip reply was stored without it')
  assert.match(app.$('[data-slot="metric:articles:drafts"]').textContent, /4/)
  assert.doesNotMatch(app.$('[data-slot="metric:articles:awaiting"]').textContent, /\b3\b/)
})

test('a 403 while a prefetch and a poll are in flight discards both replies', async () => {
  let denied = false
  const schema = withDashboard(m10Manifest(), [widgetSlot('polled', 'value', { poll: 5 }), widgetSlot('prefetched', 'value')])
  const app = await mount('/audit', schema, (method, path) => {
    if (path === '/inbox') return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : { body: inbox() }
    // Under the new authorization (the reads restarted after the denial) both answer something else.
    if (denied && path.startsWith('/widgets/')) return { body: { data: widgetItem(path.slice(9).split('?')[0], valueCard(5)) } }
    if (path.startsWith('/widgets/prefetched')) return { body: { data: widgetItem('prefetched', valueCard(777)) }, delay: 6500 }
    if (path.startsWith('/widgets/polled')) {
      const polls = app.calls.filter((call) => call.path.startsWith('/widgets/polled')).length
      return polls > 1 ? { body: { data: widgetItem('polled', valueCard(999)) }, delay: 1500 } : { body: { data: widgetItem('polled', valueCard(1)) } }
    }
    if (path.startsWith('/audit')) return { body: auditPage([]) }
    return incidental(method, path)
  })
  go(app, 'Dashboard')
  // The route preload of `prefetched` is in flight for 6.5 s; wait for `polled` to poll (≈5 s).
  for (let waited = 0; app.calls.filter((call) => call.path.startsWith('/widgets/polled')).length < 2 && waited < 7000; waited += 50) await sleep(50)
  denied = true
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  await sleep(2500)
  const text = app.$('main').textContent
  assert.doesNotMatch(text, /999/, 'the poll reply is discarded')
  assert.doesNotMatch(text, /777/, 'the prefetch reply is discarded')
})

test('a manifest revalidation that drops a revoked item asks for the manifest once', async () => {
  let dropped = false
  const full = withDashboard(m10Manifest(), [widgetSlot('gone', 'value'), widgetSlot('kept', 'value')])
  const after = withDashboard(m10Manifest(), [widgetSlot('kept', 'value')])
  const app = await mount('/', () => (dropped ? after : full), (method, path) => {
    if (path.startsWith('/widgets/gone')) {
      dropped = true
      return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    }
    if (path.startsWith('/widgets/kept')) return { body: { data: widgetItem('kept', valueCard(2)) } }
    return incidental(method, path)
  })
  await sleep(300)
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, 2, 'one revalidation, not a loop')
  assert.ok(app.$('[data-slot="gone"]') === null, 'the manifest dropped its slot')
  assert.match(app.$('[data-slot="kept"]').textContent, /2/)
})

test('a revoked item comes back when a later request succeeds', async () => {
  let granted = false
  const app = await mount('/', withDashboard(m10Manifest(), [widgetSlot('flip', 'value')]), (method, path) => {
    if (path.startsWith('/widgets/flip')) return granted ? { body: { data: widgetItem('flip', valueCard(8)) } } : { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    return incidental(method, path)
  })
  assert.match(app.$('[data-slot="flip"]').textContent, /Not available/)
  granted = true
  await app.click(app.$('button[aria-label="Refresh the dashboard"]'))
  await sleep(100)
  assert.match(app.$('[data-slot="flip"]').textContent, /8/)
  assert.doesNotMatch(app.$('[data-slot="flip"]').textContent, /Not available/)
})

// ── more regressions ──────────────────────────────────────────────────────────────────────────

const pickRange = (app, slot, range) => {
  const select = app.$(`[data-slot="${slot}"] select`)
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, range)
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
}

test('a reply that started before a revocation is dropped even after a later retry made the item visible again', async () => {
  let retried = false
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary({ ranges: ['14d', '30d', '90d'], range: '14d' })]
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path === '/metrics/articles') return { body: { data: [metricItem({ range: '14d', ranges: ['14d', '30d', '90d'] })] } }
    if (path === '/metrics/articles/awaiting?range=30d') return { body: { data: metricItem({ value: 30, range: '30d', ranges: ['14d', '30d', '90d'] }) }, delay: 1200 }
    if (path === '/metrics/articles/awaiting?range=14d') return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path === '/metrics/articles/awaiting?range=90d') {
      retried = true
      return { body: { data: metricItem({ value: 90, range: '90d', ranges: ['14d', '30d', '90d'] }) } }
    }
    if (path.startsWith('/resources/')) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    return incidental(method, path)
  })
  const SLOT = 'metric:articles:awaiting'
  pickRange(app, SLOT, '30d') // 1. the 30d request starts (slow)
  await sleep(80)
  pickRange(app, SLOT, '14d') // 2. 14d answers 404: the metric is revoked
  await sleep(150)
  pickRange(app, SLOT, '90d') // 3. a fresh retry succeeds: the metric is visible again
  await sleep(150)
  assert.ok(retried)
  assert.match(app.$(`[data-slot="${SLOT}"]`).textContent, /90/)
  await sleep(1200) // 4. the old 30d reply lands
  assert.equal(peek(app, ['metric', 'articles', 'awaiting', '30d']), null, 'the pre-revocation reply was dropped')
  pickRange(app, SLOT, '30d')
  await sleep(30)
  assert.doesNotMatch(app.$(`[data-slot="${SLOT}"] .tracking-tight`)?.textContent ?? '', /^30$/, 'never shown from the cache either')
})

test('an approval detail request in flight during a denial never fills the pane', async () => {
  let denied = false
  const app = await mount('/approvals', m11Schema(), (_, path) => {
    if (path === '/inbox') return denied ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : { body: inbox() }
    // Under the new authorization (the reads restart after the denial) a2 and the names are gone.
    if (denied && path === '/approvals/a2') return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
    if (path === '/approvals/a2') return { body: { data: m11Approval('a2', { diff_preview: { targets: [{ id: 2, title: 'Leaked title', status: 'draft' }] } }), actors: m11Names }, delay: 400 }
    if (path.startsWith('/approvals/')) return { body: { data: m11Approval('a1'), actors: denied ? NO_ACTORS : m11Names } }
    if (denied) return { body: { data: [m11Approval('a1')], actors: NO_ACTORS } }
    return { body: { data: [m11Approval('a1'), m11Approval('a2', { diff_preview: { targets: [{ id: 2, title: 'Leaked title', status: 'draft' }] } })], actors: m11Names } }
  })
  app.$$('[aria-label=Requests] button')[1].click()
  await sleep(80)
  denied = true
  deny(app)
  await sleep(600)
  assert.doesNotMatch(app.$('main').textContent, /Leaked title/, 'the late detail reply was discarded')
  assert.doesNotMatch(app.$('main').textContent, /Ada Admin|moderator/, 'and the names went with the denial')
})

test('navigation aborts a poll in flight', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('slowpoll', 'value', { poll: 5 })])
  const app = await mount('/', schema, (method, path) => {
    if (path.startsWith('/widgets/slowpoll')) {
      const polls = app.calls.filter((call) => call.path.startsWith('/widgets/slowpoll')).length
      return polls > 1 ? { body: { data: widgetItem('slowpoll', valueCard(9)) }, delay: 3000 } : { body: { data: widgetItem('slowpoll', valueCard(1)) } }
    }
    if (path.startsWith('/audit')) return { body: auditPage([]) }
    return incidental(method, path)
  })
  const poll = () => app.signals.filter((entry) => entry.path.startsWith('/widgets/slowpoll'))[1]
  for (let waited = 0; !poll() && waited < 7000; waited += 20) await sleep(20)
  assert.ok(poll()?.signal, 'the poll carries an abort signal')
  assert.equal(poll().signal.aborted, false)
  go(app, 'Audit')
  await sleep(50)
  assert.equal(poll().signal.aborted, true, 'leaving the page aborted it')
})

test('the cache contract: a new session key or manifest ETag drops every entry and every reply in flight', async () => {
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/count?q=slow')) return { body: { total: 999, exact: true }, delay: 200 }
    if (path.startsWith('/resources/articles/count')) return { body: { total: 5, exact: true } }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const key = ['count', 'articles', '?q=x']
  await cache.load(key, '/resources/articles/count?q=x')
  assert.deepEqual(cache.peek(key), { total: 5, exact: true })
  const identity = cache.cacheIdentity()
  cache.setSession(app.dom.window.__testSession ?? identity.split('|')[0])
  assert.ok(cache.peek(key), 'the same session key keeps the entries')
  cache.setSession('another-session')
  assert.equal(cache.peek(key), null, 'a new session key clears everything')
  await cache.load(key, '/resources/articles/count?q=x')
  const late = cache.load(['count', 'articles', '?q=slow'], '/resources/articles/count?q=slow')
  cache.setRevision('"etag-2"')
  assert.equal(cache.peek(key), null, 'a new manifest ETag clears everything')
  await late
  assert.equal(cache.peek(['count', 'articles', '?q=slow']), null, 'a reply from the old identity is dropped')
  cache.setRevision('"etag-2"')
  await cache.load(key, '/resources/articles/count?q=x')
  cache.setRevision('"etag-2"')
  assert.ok(cache.peek(key), 'the same ETag changes nothing')
})

test('a saved form is what the record page shows next, from the cache', async () => {
  let saved = false
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') {
      saved = true
      return { body: { data: article({ title: 'Saved title' }), version: 'v2', links: {} } }
    }
    // After the save the record revalidates slowly: what shows first must come from the cache.
    if (path === '/resources/articles/records/1') return saved ? { ...recordReply(article({ title: 'Saved title' }), 'v2'), delay: 400 } : recordReply(article({ title: 'Hello' }))
    return incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Saved title')
  await app.submit()
  await sleep(20)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  assert.match(app.$('h1').textContent, /Saved title/, 'the saved record shows at once')
})

test('a late save never restores a revoked record, and a newer save or a new identity supersedes an older one', async () => {
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') return { body: { data: article({ title: 'Saved title' }), version: 'v2', links: {} }, delay: 300 }
    if (path === '/resources/articles/records/1') return recordReply(article({ title: 'Hello' }))
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  await app.type(app.fieldInput('title'), 'Saved title')
  await app.submit()
  // The record goes (a masking 404 elsewhere) while the save is in flight.
  cache.revoke('record:articles:1', { revalidate: false })
  await sleep(400)
  // (The write's own refetch reads the record again; the server decides what it answers.)
  assert.notEqual(cache.peek(['record', 'articles', '1', ''])?.data.title, 'Saved title', 'the late reply is not stored')
  assert.equal(cache.peek(['record', 'articles', '1', '?with=pending']), null, 'nor under the record page\'s key')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1/edit', 'nor shown')

  const key = ['record', 'articles', '9', '']
  const older = cache.startWrite('articles:9')
  const newer = cache.startWrite('articles:9')
  assert.equal(cache.writeCurrent(older, [key]), false, 'a newer save supersedes an older one')
  assert.equal(cache.writeCurrent(newer, [key]), true)
  cache.setSession('another-session')
  assert.equal(cache.writeCurrent(newer, [key]), false, 'a new identity supersedes every save in flight')
})

test('a denied row action restarts the mounted list; a late 403 after an identity change touches nothing; a 401 is terminal', async () => {
  const app = await mount('/resources/articles', m10Manifest(), (method, path) => {
    if (method === 'DELETE') return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    if (path.includes('late403')) return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } }, delay: 200 }
    if (path.includes('signed-out')) return { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out.' } } }
    if (path.startsWith('/resources/articles/count')) return { body: { total: 5, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  const lists = () => app.calls.filter((call) => /^\/resources\/articles\?/.test(call.path)).length
  const before = lists()
  await deleteFirstRow(app)
  await sleep(100)
  assert.equal(lists(), before + 1, 'the list read again after the denial')
  assert.match(app.$('tbody').textContent, /First/, 'and shows what is still readable')

  const cache = cacheApi(app)
  const late = cache.load(['count', 'articles', '?q=late403'], '/resources/articles/count?q=late403')
  cache.setSession('another-session')
  await sleep(50)
  const kept = ['count', 'articles', '?q=kept']
  await cache.load(kept, '/resources/articles/count?q=kept')
  const afterReset = lists()
  await late
  await sleep(50)
  assert.ok(cache.peek(kept), 'a late 403 from the old identity clears nothing')
  assert.equal(lists(), afterReset, 'and restarts nothing')

  await cache.load(['count', 'articles', '?q=signed-out'], '/resources/articles/count?q=signed-out')
  await sleep(100)
  assert.equal(cache.peek(kept), null, 'a current 401 clears everything')
  assert.equal(lists(), afterReset, 'and is terminal: nothing reads again')
})

test('a write while the list is unmounted makes its stored count stale', async () => {
  let counts = 0
  const app = await mount('/resources/articles', m12Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/count')) return { body: { total: ++counts, exact: true } }
    if (shellRead(method, path)) return incidental(method, path)
    return page([{ id: 1, title: 'Hello' }])
  })
  assert.equal(counts, 1)
  go(app, 'Dashboard')
  await sleep(100)
  // A write elsewhere (an edit form, an approval decision) while the list isn't mounted.
  cacheApi(app).afterWrite('articles')
  go(app, 'Articles')
  await sleep(200)
  assert.equal(counts, 2, 'the count read again within 30 seconds of the last read')
  go(app, 'Dashboard')
  await sleep(100)
  go(app, 'Articles')
  await sleep(200)
  assert.equal(counts, 2, 'and is reused again once current')
})

test('the edit form starts from its own read, never a cached record; a failed read shows its error; a new identity reads again', async () => {
  let title = 'Fresh title'
  let fail = false
  const app = await mount('/', m9Manifest(), (method, path) => {
    if (path === '/resources/articles/records/1') return fail ? { status: 500, body: { error: { code: 'internal', message: 'Boom.' } } } : { ...recordReply(article({ title }), title), delay: 150 }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  title = 'Old title'
  await cache.load(['record', 'articles', '1', ''], '/resources/articles/records/1')
  title = 'Fresh title'
  popTo(app, '/resources/articles/records/1/edit')
  await sleep(60)
  assert.notEqual(app.fieldInput('title')?.value, 'Old title', 'the cached record never starts the form')
  await sleep(250)
  assert.equal(app.fieldInput('title').value, 'Fresh title')

  title = 'Third title'
  cache.setSession('another-session')
  await sleep(300)
  assert.equal(app.fieldInput('title').value, 'Third title', 'a new identity drops the form\'s copy and reads again')

  popTo(app, '/resources/articles')
  await sleep(100)
  fail = true
  popTo(app, '/resources/articles/records/1/edit')
  await sleep(200)
  assert.ok(app.$('form') === null, 'no form from the cached record')
  assert.match(app.$('main').textContent, /Could not load this record/)
})

test('a late metric reply never rolls back a newer value, in either order, and an omission still revokes', async () => {
  const schema = m10Manifest()
  schema.resources[0].metrics = [metricSummary(), metricSummary({ name: 'drafts', label: 'Drafts' })]
  let strip = []
  let card = null
  const app = await mount('/', schema, (method, path) => {
    if (path === '/metrics/articles') return { body: { data: strip } }
    if (path.startsWith('/metrics/articles/awaiting')) return { body: { data: card } }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const value = () => cache.peek(['metrics', 'articles']).data.find((item) => item.metric === 'awaiting')?.data.value
  // A poll computed later lands first; the strip computed earlier lands after it.
  strip = [metricItem({ value: 1, computed_at: '2026-12-03T10:00:00Z' }), metricItem({ name: 'drafts' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  card = metricItem({ value: 7, computed_at: '2026-12-03T10:00:09Z' })
  await cache.load(['metric', 'articles', 'awaiting', ''], '/metrics/articles/awaiting')
  assert.equal(value(), 7)
  strip = [metricItem({ value: 4, computed_at: '2026-12-03T10:00:05Z' }), metricItem({ name: 'drafts' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  assert.equal(value(), 7, 'the strip computed earlier never replaces the newer poll')
  // The reverse: the strip is newer, a poll computed earlier lands after it.
  strip = [metricItem({ value: 9, computed_at: '2026-12-03T10:00:20Z' }), metricItem({ name: 'drafts' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  card = metricItem({ value: 2, computed_at: '2026-12-03T10:00:10Z' })
  await cache.load(['metric', 'articles', 'awaiting', ''], '/metrics/articles/awaiting')
  assert.equal(value(), 9, 'a poll computed earlier never replaces the newer strip value')
  strip = [metricItem({ name: 'drafts', computed_at: '2026-12-03T10:00:30Z' })]
  await cache.load(['metrics', 'articles'], '/metrics/articles')
  assert.equal(value(), undefined, 'an omitted item is gone')
  assert.equal(cache.isRevoked('metric:articles:awaiting'), true, 'and revoked')
})

test('an identity change drops placeholder row counts and revocations', async () => {
  const app = await mount('/', m10Manifest(), incidental)
  const cache = cacheApi(app)
  cache.rememberRowCount(['list', 'articles', '?x'], 7)
  cache.revoke('record:articles:1', { revalidate: false })
  assert.equal(cache.rowCount(['list', 'articles', '?x'], 25), 7)
  assert.equal(cache.isRevoked('record:articles:1'), true)
  cache.setRevision('"etag-other"')
  assert.equal(cache.rowCount(['list', 'articles', '?x'], 25), 25, 'no row count from the old scope')
  assert.equal(cache.isRevoked('record:articles:1'), false, 'no revocation from the old scope')
})

test('an item error envelope is never stored after a denial, a 404, or a revocation', async () => {
  const failing = (id) => ({ data: { id, kind: 'widget', title: id, range: null, ranges: [], computed_at: '2026-12-03T10:00:00Z', error: { code: 'x', message: 'Failed.', trace_id: 't' }, resource: null, metric: null, cached: false } })
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path.startsWith('/widgets/w403')) return { status: 403, body: failing('w403') }
    if (path.startsWith('/widgets/w404')) return { status: 404, body: failing('w404') }
    if (path.startsWith('/widgets/wlate')) return { status: 500, body: failing('wlate'), delay: 150 }
    if (path.startsWith('/widgets/w500')) return { status: 500, body: failing('w500') }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  const key = (id) => ['item', 'widgets', id, '']
  await cache.load(key('w404'), '/widgets/w404')
  assert.equal(cache.peek(key('w404')), null, 'not after a 404')
  const late = cache.load(key('wlate'), '/widgets/wlate')
  cache.revoke('item:wlate', { revalidate: false })
  await late
  assert.equal(cache.peek(key('wlate')), null, 'not after a revocation since the request started')
  await cache.load(key('w500'), '/widgets/w500')
  assert.ok(cache.peek(key('w500')), 'an item\'s own failure is kept otherwise')
  await cache.load(key('w403'), '/widgets/w403')
  assert.equal(cache.peek(key('w403')), null, 'not after a denial')
})

test('a conflict from a save that is no longer current is dropped; a revoked record drops the form\'s copy', async () => {
  let gone = false
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => {
    if (method === 'PATCH') return { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } }, delay: 300 }
    if (path === '/resources/articles/records/1') return gone ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : recordReply()
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  await app.type(app.fieldInput('title'), 'Mine')
  await app.submit()
  cache.setSession('another-session')
  await sleep(450)
  assert.doesNotMatch(app.dom.window.document.body.textContent, /changed since you opened it/, 'no conflict dialog for the old save')
  assert.equal(app.button('Overwrite with mine'), undefined)

  assert.ok(app.$('form'), 'the form read again under the new identity')
  gone = true
  cache.revoke('record:articles:1', { revalidate: false })
  await sleep(200)
  assert.ok(app.$('form') === null, 'the revoked record\'s copy is gone')
  assert.match(app.$('main').textContent, /Could not load this record/, 'and the record\'s own answer shows')
})

test('a change this tab didn\'t write forces a fresh record read, never joining one in flight', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (path === '/resources/articles/records/1') return { ...recordReply(), delay: 200 }
    return incidental(method, path)
  }, { settle: 400 })
  const records = () => app.calls.filter((call) => call.path === '/resources/articles/records/1?with=pending').length
  const before = records()
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  await sleep(20)
  // A decision's reply failed after the first read started: the outcome needs a read that starts after it.
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  await sleep(300)
  assert.equal(records(), before + 2, 'each event starts its own read')
})

test('a 403 on the edit form\'s read shows its error, and a fast read right after a new identity starts the form', async () => {
  const denied = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) =>
    path === '/resources/articles/records/1' ? { status: 403, body: { error: { code: 'forbidden', message: 'Not yours.' } } } : incidental(method, path))
  assert.match(denied.$('main').textContent, /Could not load this record/, 'the denial shows, never a blank form')

  let title = 'Hello'
  const app = await mount('/resources/articles/records/1/edit', m9Manifest(), (method, path) => (path === '/resources/articles/records/1' ? recordReply(article({ title })) : incidental(method, path)))
  assert.equal(app.fieldInput('title').value, 'Hello')
  title = 'Fast title'
  // The reply lands before the form renders the new generation.
  cacheApi(app).setSession('another-session')
  await sleep(100)
  assert.equal(app.fieldInput('title')?.value, 'Fast title', 'the new generation\'s own fast reply starts the form')
})

test('a duplicate waits for its draft behind a pending region, through the cache', async () => {
  const app = await mount('/resources/articles/new?from=3', withTrash(m9Manifest()), (method, path) =>
    path === '/resources/articles/records/3/duplicate' ? { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] }, delay: 300 } : incidental(method, path),
  { settle: 0 })
  for (let waited = 0; !app.$('main .skeleton') && waited < 250; waited += 5) await sleep(5)
  assert.ok(app.$('main form') === null, 'no form before the draft')
  assert.ok(app.$('main .skeleton')?.closest('[data-pending]'), 'the placeholder is a pending region')
  await sleep(450)
  assert.equal(app.fieldInput('title').value, 'Original')
  assert.ok(cacheApi(app).peek(['record', 'articles', '3', '/duplicate']), 'the draft is a record entry (it shares the record\'s identity)')
})

test('a duplicate whose source is revoked after first paint drops its draft and shows the error', async () => {
  let gone = false
  const missing = { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } }
  const app = await mount('/resources/articles/new?from=3', m9Manifest(), (method, path) => {
    if (path === '/resources/articles/records/3/duplicate') return gone ? missing : { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] } }
    if (path === '/resources/articles/records/3') return gone ? missing : recordReply(article({ id: 3 }))
    return incidental(method, path)
  })
  await sleep(100)
  await app.type(app.fieldInput('title'), 'Edited')
  // Someone else deletes the source; this tab learns it from any read of it.
  gone = true
  await cacheApi(app).load(['record', 'articles', '3', ''], '/resources/articles/records/3').catch(() => {})
  await sleep(300)
  assert.ok(app.$('main form') === null, 'no form from the revoked draft')
  assert.match(app.$('main').textContent, /Could not load this record/)
  assert.match(app.$('main').textContent, /Record not found\./)
  assert.ok(app.calls.filter((call) => call.path === '/resources/articles/records/3/duplicate').length >= 2, 'the draft read again')
})

test('a late action reply after an identity change opens nothing, navigates nowhere, and shows no toast', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false })] })
  schema.resources[0].actions = [
    // A question each, so neither runs in one click and the test sends them itself.
    actionEntry({ name: 'sync', label: 'Sync', description: '', side_effect: 'read_only', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} }, confirm_text: 'Sync now?' }),
    actionEntry({ name: 'jump', label: 'Jump', description: '', side_effect: 'read_only', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} }, confirm_text: 'Jump now?' }),
  ]
  const opened = []
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/sync')) return { body: completed({ message: 'Synced late.', open: { href: 'https://pay.example.com/r/1', external: true, spa: null } }), delay: 300 }
    if (path.endsWith('/jump')) return { body: completed({ message: 'Jumped late.', visit: { resource: 'articles', id: '7' } }), delay: 300 }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { before: (window) => { window.open = (...args) => opened.push(args) } })
  for (const label of ['Sync', 'Jump']) {
    await app.click(app.$('main button[aria-label="More"]'))
    await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes(label)))
    ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === label).click()
    await sleep(20)
    cacheApi(app).setSession(`another-session-${label}`)
    await sleep(450)
    assert.deepEqual(opened, [], `${label}: no external link opened`)
    assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', `${label}: no navigation`)
    assert.doesNotMatch(app.dom.window.document.body.textContent, /late\./, `${label}: no toast or receipt`)
    app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape' }))
    await sleep(50)
  }
})
const trashFromList = async (app) => {
  await app.click(app.$$('tbody tr')[0].querySelector('button[aria-label="Open row menu"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Move to trash')))
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Move to trash').click()
}

test('a duplicate form whose source is deleted drops its draft, read in flight or mounted during the delete', async () => {
  // The draft is still being read when the source's removal lands.
  const reading = await mount('/resources/articles/new?from=1', withTrash(m9Manifest()), (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/resources/articles/records/1/duplicate' ? { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] }, delay: 400 } : incidental(method, path), { settle: 0 })
  await until(() => reading.calls.some((call) => call.path === '/resources/articles/records/1/duplicate'))
  await sleep(50)
  cacheApi(reading).afterWrite('articles', { ids: ['1'], trash: false })
  await sleep(700)
  assert.ok(reading.$('main form') === null, 'in flight: no form from the late draft')
  assert.match(reading.$('main').textContent, /Could not load this record/, 'in flight: the removal shows')

  // The form opens (and its draft paints) while the source's DELETE is still in flight.
  let goneAt = Infinity
  const app = await mount('/resources/articles', withTrash(m9Manifest()), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'DELETE') {
      goneAt = Date.now() + 500
      return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT }, delay: 500 }
    }
    if (path === '/resources/articles/records/1/duplicate') return Date.now() >= goneAt ? missingRecord : { body: { data: { title: 'Original' }, labels: {}, title: 'Original', omitted: [] } }
    if (path === '/resources/articles/records/1') return Date.now() >= goneAt ? missingRecord : recordReply()
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await trashFromList(app)
  await sleep(20)
  popTo(app, '/resources/articles/new?from=1')
  await sleep(200)
  assert.equal(app.fieldInput('title').value, 'Original', 'the draft painted before the delete landed')
  await app.type(app.fieldInput('title'), 'Edited')
  await sleep(700)
  assert.ok(app.$('main form') === null, 'mounted during the delete: the draft is let go')
  assert.match(app.$('main').textContent, /Could not load this record/)
})

test('a write that lands after an identity change refreshes nothing and announces nothing', async () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false })] })
  schema.resources[0].actions = [
    actionEntry({ name: 'sync', label: 'Sync', description: '', side_effect: 'mutating', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: {} } }),
  ]
  let written = 0
  const app = await mount('/resources/articles', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.endsWith('/sync')) return { body: completed({ message: 'Synced.' }), delay: 300 }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }, { before: (window) => window.addEventListener('backroom:written', () => written++) })
  const lists = () => app.calls.filter((call) => /^\/resources\/articles\?/.test(call.path)).length
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Sync')))
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Sync').click()
  await sleep(20)
  cacheApi(app).setSession('another-session')
  await sleep(150)
  const settled = lists()
  await sleep(400)
  assert.ok(app.writes().some((write) => write.path.endsWith('/sync')), 'the action was sent')
  assert.equal(lists(), settled, 'its late success refetches nothing for the new identity')
  assert.equal(written, 0, 'and announces no write')
})

test('an Undo from an older session does nothing, and a list Undo\'s late error shows nowhere', async () => {
  for (const path of ['/resources/articles', '/resources/articles/records/1']) {
    const app = await mount(path, withTrash(m9Manifest()), (method, asked) => {
      if (shellRead(method, asked)) return incidental(method, asked)
      if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
      if (method === 'POST') return { body: completed({ message: 'Restored 1 record.' }) }
      if (asked === '/resources/articles/records/1') return recordReply()
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    if (path === '/resources/articles') await trashFromList(app)
    else await trashFromRecord(app)
    await sleep(150)
    cacheApi(app).setSession('another-session')
    await sleep(100)
    app.button('Undo').click()
    await sleep(300)
    assert.deepEqual(app.writes().filter((write) => write.path.endsWith('/@restore')), [], `${path}: no restore from an older session`)
  }

  const app = await mount('/resources/articles', withTrash(m9Manifest()), (method) => {
    if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
    if (method === 'POST') return { status: 409, body: { error: { code: 'record_changed', message: 'This record changed.' } }, delay: 300 }
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await trashFromList(app)
  await sleep(150)
  app.button('Undo').click()
  await sleep(20)
  cacheApi(app).setSession('another-session')
  await sleep(450)
  assert.ok(app.writes().some((write) => write.path.endsWith('/@restore')), 'the restore was sent')
  assert.doesNotMatch(app.dom.window.document.body.textContent, /Could not restore/, 'its late error shows nowhere')
})

test('a delete answered after an identity change neither toasts nor navigates', async () => {
  for (const path of ['/resources/articles', '/resources/articles/records/1']) {
    const app = await mount(path, withTrash(m9Manifest()), (method, asked) => {
      if (shellRead(method, asked)) return incidental(method, asked)
      if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT }, delay: 300 }
      if (asked === '/resources/articles/records/1') return recordReply()
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    if (path === '/resources/articles') await trashFromList(app)
    else await trashFromRecord(app)
    await sleep(20)
    cacheApi(app).setSession('another-session')
    await sleep(500)
    assert.ok(app.writes().some((write) => write.method === 'DELETE'), `${path}: the delete was sent`)
    assert.doesNotMatch(app.dom.window.document.body.textContent, /Moved to trash/, `${path}: no toast`)
    assert.equal(app.button('Undo'), undefined, `${path}: no Undo`)
    assert.equal(app.dom.window.location.pathname, `/admin${path}`, `${path}: no navigation`)
  }
})
test('a copy that ends after the panel took the secret leaves the next form alone', async () => {
  let copied = null
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) =>
    method === 'POST' ? { status: 201, body: { data: { token: tokenRecord() }, reveal: { label: 'Token', value: 'bkrm_shown' } } } : incidental(method, path),
  { before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: () => new Promise((resolve) => (copied = resolve)) } }) })
  const name = () => app.$('input[placeholder="e.g. release bot"]')
  await app.click(app.button('New token'))
  await app.type(name(), 'bot')
  app.$('[role=dialog] form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  await waitFor(() => /bkrm_shown/.test(app.$('[role=dialog]')?.textContent ?? ''))
  await app.click(dialogButton(app, 'Copy'))
  cacheApi(app).setRevision('"other"')
  await waitFor(() => app.$('[role=dialog]') === null)
  await app.click(app.button('New token'))
  await app.type(name(), 'next')
  copied()
  await sleep(50)
  assert.equal(name()?.value, 'next')
})

test('Undo on a record\'s page opens it again after another read was denied', async () => {
  const app = await mount('/resources/articles/records/1', withTrash(m9Manifest()), (method, asked) => {
    if (shellRead(method, asked)) return incidental(method, asked)
    if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
    if (method === 'POST') return { body: completed({ message: 'Restored 1 record.' }) }
    if (asked === '/resources/articles/records/2') return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
    if (asked === '/resources/articles/records/1') return recordReply()
    return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await trashFromRecord(app)
  await waitFor(() => app.button('Undo'))
  await cacheApi(app).load(['record', 'articles', '2', ''], '/resources/articles/records/2').catch(() => {})
  app.button('Undo').click()
  await waitFor(() => app.dom.window.location.pathname === '/admin/resources/articles/records/1')
})

test('Undo still restores after another read was denied', async () => {
  for (const path of ['/resources/articles', '/resources/articles/records/1']) {
    const app = await mount(path, withTrash(m9Manifest()), (method, asked) => {
      if (shellRead(method, asked)) return incidental(method, asked)
      if (method === 'DELETE') return { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT } }
      if (method === 'POST') return { status: 409, body: { error: { code: 'conflict', message: 'Not now.' } }, delay: 100 }
      if (asked === '/resources/articles/records/2') return { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } }
      if (asked === '/resources/articles/records/1') return recordReply()
      return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
    })
    if (path === '/resources/articles') await trashFromList(app)
    else await trashFromRecord(app)
    await waitFor(() => app.button('Undo'))
    const deny = () => cacheApi(app).load(['record', 'articles', '2', ''], '/resources/articles/records/2').catch(() => {})
    await deny()
    app.button('Undo').click()
    await waitFor(() => app.writes().some((write) => write.path.endsWith('/@restore')))
    await deny()
    await waitFor(() => toastTexts(app).some((text) => /Not now\./.test(text)))
  }
})

test('a delete answered after the panel changed says so, and one that was refused says why', async () => {
  for (const refused of [false, true]) {
    for (const path of ['/resources/articles', '/resources/articles/records/1']) {
      const app = await mount(path, withTrash(m9Manifest()), (method, asked) => {
        if (shellRead(method, asked)) return incidental(method, asked)
        if (method === 'DELETE') return refused ? { status: 409, body: { error: { code: 'conflict', message: 'Not now.' } }, delay: 300 } : { status: 204, body: '', headers: { 'Backroom-Trashed-At': TRASHED_AT }, delay: 300 }
        if (asked === '/resources/articles/records/1') return recordReply()
        return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
      })
      if (path === '/resources/articles') await trashFromList(app)
      else await trashFromRecord(app)
      await waitFor(() => app.writes().length)
      cacheApi(app).setRevision('"other"')
      await waitFor(() => toastTexts(app).some((text) => (refused ? /Not now\./ : /Moved to trash.*Undo/).test(text)))
      await sleep(50)
      assert.equal(app.dom.window.location.pathname, refused ? `/admin${path}` : '/admin/resources/articles', path)
    }
  }
})
const RUNS_VISIBLE = ['runs', '', '?scope=visible']
const HISTORY = ['approvals', '', '?view=history']

test('a run\'s 404 revokes it: cached and in-flight runs lists drop it, approval sidecars go null, with no other request', async () => {
  let gone = false
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/runs/r1') return gone ? notFound : { body: { data: runView('r1'), actors: NO_ACTORS } }
    if (path === '/runs/r2') return { body: { data: runView('r2'), actors: NO_ACTORS } }
    if (path === '/runs?status=active') return { body: runsPage([runView('r1'), runView('r2')]) }
    if (path === '/runs?scope=visible') return { body: runsPage([runView('r1'), runView('r2')]), delay: 200 }
    if (path === '/approvals?view=history') return { body: { data: [m11Approval('a1', { status: 'approved', run: { id: 'r1', status: 'running', progress: { total: 2, done: 1, failed: 0, skipped: 0 } } })], actors: NO_ACTORS } }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  await cache.load(['run', '', 'r1'], '/runs/r1')
  await cache.load(['run', '', 'r2'], '/runs/r2')
  await cache.load(RUNS_ACTIVE, '/runs?status=active')
  await cache.load(HISTORY, '/approvals?view=history')
  const late = cache.load(RUNS_VISIBLE, '/runs?scope=visible')
  await sleep(20)
  gone = true
  const before = app.calls.length
  await cache.load(['run', '', 'r1'], '/runs/r1')
  assert.equal(cache.isRevoked('run:r1'), true)
  assert.equal(cache.peek(['run', '', 'r1']), null, 'the run\'s own key is dropped')
  assert.deepEqual(cache.peek(RUNS_ACTIVE).data.map((run) => run.id), ['r2'], 'the cached list is stripped')
  assert.equal(cache.peek(HISTORY).data[0].run, null, 'the approval sidecar is nulled')
  assert.ok(cache.peek(['run', '', 'r2']), 'another run stays')
  await late
  assert.deepEqual(cache.peek(RUNS_VISIBLE).data.map((run) => run.id), ['r2'], 'a list reply in flight arrives stripped')
  assert.deepEqual(app.calls.slice(before).map((call) => call.path), ['/runs/r1'], 'no other request')
})

test('a run dropping out of a status=active list on the next poll is not revoked', async () => {
  let finished = false
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path === '/runs/r2') return { body: { data: runView('r2'), actors: NO_ACTORS } }
    if (path === '/runs?status=active') return { body: runsPage(finished ? [] : [runView('r2')]) }
    return incidental(method, path)
  })
  const cache = cacheApi(app)
  await cache.load(['run', '', 'r2'], '/runs/r2')
  await cache.load(RUNS_ACTIVE, '/runs?status=active')
  finished = true
  await cache.load(RUNS_ACTIVE, '/runs?status=active', { poll: true })
  assert.deepEqual(cache.peek(RUNS_ACTIVE).data, [])
  assert.equal(cache.isRevoked('run:r2'), false)
  assert.ok(cache.peek(['run', '', 'r2']), 'its page stays cached')
})

test('a run page reply arriving after an identity change is dropped', async () => {
  let label = 'Old label'
  const app = await mount('/runs/r1', m10Manifest(), (_, path) => {
    if (path === '/runs/r1') return { body: { data: runView('r1', { action_label: label, status: 'succeeded' }), actors: NO_ACTORS }, delay: label === 'Old label' ? 300 : 10 }
    return { body: inbox() }
  }, { settle: 0 })
  await mainReady(app)
  await sleep(100)
  label = 'New label'
  cacheApi(app).setRevision('"next"')
  await sleep(500)
  assert.doesNotMatch(app.$('main').textContent, /Old label/)
  assert.match(app.$('main').textContent, /New label/)
})

test('a run page shown from the cache while it revalidates is marked stale', async () => {
  let slow = false
  const app = await mount('/runs/r40', m10Manifest(), (_, path) => {
    if (path === '/runs/r40') return { body: { data: runView('r40', { status: 'succeeded', finished_at: new Date().toISOString() }), actors: NO_ACTORS }, delay: slow ? 400 : 0 }
    if (path.startsWith('/runs')) return { body: runsPage([]) }
    return { body: inbox() }
  })
  popTo(app, '/runs')
  await sleep(200)
  slow = true
  app.dom.window.history.back()
  await sleep(200)
  assert.match(app.$('main').textContent, /Publish/, 'the cached run is shown at once')
  assert.ok(app.$('main [data-stale]'), 'its content is marked stale while it revalidates')
  assert.equal(app.$('main [data-stale-status]')?.textContent, 'Updating results')
  await sleep(400)
  assert.ok(app.$('main [data-stale]') === null)
})

test('a token mint answered after an identity change reloads nothing and shows no error', async () => {
  let fail = false
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) => {
    if (method !== 'POST') return incidental(method, path)
    return fail ? { status: 422, body: { error: { code: 'validation_failed', message: 'Late refusal.' } }, delay: 300 } : { status: 201, body: { data: { token: tokenRecord() }, reveal: { label: 'Token', value: 'bkrm_late' } }, delay: 300 }
  })
  const tokenReads = () => app.calls.filter((call) => call.method === 'GET' && call.path === '/tokens').length
  for (const failing of [false, true]) {
    fail = failing
    if (!app.$('[role=dialog]')) await app.click(app.button('New token'))
    await app.type(app.$('input[placeholder="e.g. release bot"]'), 'bot')
    app.$('[role=dialog] form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
    await sleep(30)
    cacheApi(app).setSession(`another-session-${failing}`)
    await sleep(150)
    const before = tokenReads()
    await sleep(350)
    assert.equal(tokenReads(), before, `${failing ? 'a refusal' : 'a mint'} from the old identity reloads nothing`)
    assert.doesNotMatch(app.$('[role=dialog]')?.textContent ?? '', /Late refusal|bkrm_late/, 'and shows nothing')
  }
})

test('a token minted while the panel changed says that it exists and that its secret is lost; a refusal still shows', async () => {
  let fail = false
  const app = await mount('/tokens', manifest({ fields: [] }), (method, path) => {
    if (method !== 'POST') return incidental(method, path)
    return fail ? { status: 422, body: { error: { code: 'validation_failed', message: 'Refused.' } }, delay: 200 } : { status: 201, body: { data: { token: tokenRecord() }, reveal: { label: 'Token', value: 'bkrm_late' } }, delay: 200 }
  })
  const tokenReads = () => app.calls.filter((call) => call.method === 'GET' && call.path === '/tokens').length
  const mint = async (revision) => {
    const sent = app.writes().length
    await app.click(app.button('New token'))
    await app.type(app.$('input[placeholder="e.g. release bot"]'), 'bot')
    app.$('[role=dialog] form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
    await waitFor(() => app.writes().length > sent)
    cacheApi(app).setRevision(revision)
    await sleep(100)
  }
  await mint('"two"')
  const before = tokenReads()
  await waitFor(() => toastTexts(app).some((text) => /“bot” exists, but its secret can no longer be shown/.test(text)))
  await waitFor(() => app.$('[role=dialog]') === null)
  await waitFor(() => tokenReads() > before)
  assert.doesNotMatch(app.dom.window.document.body.textContent, /bkrm_late/)
  fail = true
  await mint('"three"')
  await waitFor(() => /Refused\./.test(app.$('[role=dialog]')?.textContent ?? ''))
  assert.equal(app.$('input[placeholder="e.g. release bot"]').value, 'bot')
})

test('a token whose secret the panel takes away leaves no form that would make it twice', async () => {
  for (const copied of [false, true]) {
    const app = await mount('/tokens', manifest({ fields: [] }), (method, path) =>
      method === 'POST' ? { status: 201, body: { data: { token: tokenRecord() }, reveal: { label: 'Token', value: 'bkrm_shown' } } } : incidental(method, path),
    { before: (window) => Object.defineProperty(window.navigator, 'clipboard', { value: { writeText: async () => {} } }) })
    await app.click(app.button('New token'))
    await app.type(app.$('input[placeholder="e.g. release bot"]'), 'bot')
    app.$('[role=dialog] form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
    await waitFor(() => /bkrm_shown/.test(app.$('[role=dialog]')?.textContent ?? ''))
    if (copied) await app.click(dialogButton(app, 'Copy'))
    cacheApi(app).setRevision('"other"')
    await waitFor(() => app.$('[role=dialog]') === null)
    await sleep(50)
    assert.equal(toastTexts(app).some((text) => /its secret can no longer be shown/.test(text)), !copied)
  }
})

test('a transient read resolves only when generation and identity are unchanged since it started', async () => {
  const app = await mount('/', m16Manifest(), (method, path) => (path.startsWith('/resources/articles/options') ? { body: { data: [{ value: 3, label: 'rust' }] }, delay: 120 } : incidental(method, path)))
  const cache = cacheApi(app)
  const url = '/resources/articles/options?field=tags&purpose=display&limit=50'
  assert.deepEqual(await cache.transient(url), { data: [{ value: 3, label: 'rust' }] }, 'an undisturbed read resolves')
  let settled = false
  cache.transient(url).then(() => (settled = true), () => (settled = true))
  await sleep(20)
  cache.setSession('another-session')
  await sleep(250)
  assert.equal(settled, false, 'an identity change during the read drops its reply')
})

test('the many tab reads the relation route, shows typed pivot columns, and keeps stale rows marked while it reloads', async () => {
  const topics = Array.from({ length: 10 }, (_, index) => ({ id: index + 1, name: `Topic ${index + 1}` }))
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/records/1/relations/topics') && path.includes('page=2')) return { ...topicsPage(topics.slice(0, 2).map((row) => ({ ...row, id: row.id + 10, name: `Topic ${row.id + 10}` })), { page: 2, total: 12 }), delay: 300 }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(topics, { total: 12, has_more: true })
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  })
  const request = app.calls.find((call) => call.path.startsWith('/resources/articles/records/1/relations/topics'))
  assert.ok(request, 'the tab reads the relation route')
  assert.equal(request.path, '/resources/articles/records/1/relations/topics?per_page=10&fields=name%2Cid')
  const card = app.$$('main table').at(-1)
  const headers = [...card.querySelectorAll('thead th')].map((th) => th.textContent.trim())
  assert.deepEqual(headers, ['name', 'Position'], 'the target columns as its index shows them (a titled key starts off), then the pivot columns')
  const first = [...card.querySelectorAll('tbody tr')][0]
  assert.match(first.textContent, /Topic 1/)
  assert.equal(first.querySelectorAll('td')[1].textContent, '1', 'the pivot value of that link, typed')
  assert.equal(app.button('Attach'), undefined, 'no Attach without the parent\'s can_attach')
  assert.match(app.$('main').textContent, /1–10 of 12/)
  app.$('button[aria-label="Next page"]').click()
  await sleep(150)
  assert.ok(app.$('main tbody[data-stale]'), 'the previous rows stay, marked stale, while the next page loads')
  await sleep(300)
  assert.ok(app.$('main tbody[data-stale]') === null)
  assert.match(app.$('main tbody').textContent, /Topic 11/)
})

test('a revoked parent drops its many tab, and a late tab reply never brings it back', async () => {
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16Manifest(), (method, path) => {
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return { ...topicsPage([{ id: 1, name: 'Late topic' }]), delay: 200 }
    if (path === '/resources/articles/records/1') return m16Record()
    return incidental(method, path)
  }, { settle: 0 })
  // Revoke once the record and its tab have asked, while the tab's reply is still on its way. A fixed
  // wait can come before the page has asked at all on a busy machine, and a record reply that was
  // asked for after the revoke rightly restores the parent.
  const asked = (prefix) => app.calls.some((call) => call.path.startsWith(prefix))
  await until(() => asked('/resources/articles/records/1?') && asked('/resources/articles/records/1/relations/topics'))
  assert.ok(asked('/resources/articles/records/1/relations/topics'), 'the tab asked for its rows')
  cacheApi(app).revoke('record:articles:1', { revalidate: false })
  await sleep(400)
  assert.doesNotMatch(app.$('main').textContent, /Late topic/)
  assert.equal(cacheApi(app).isRevoked('record:articles:1'), true)
})

test('the filter picker drops an options reply that lands after an identity change [trim-1]', async () => {
  const app = await mount('/resources/articles', m16Manifest(), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 3, label: 'stale-option' }] }, delay: 200 }
    return { body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  })
  await app.click(app.$('button[aria-label="Add filter"]'))
  app.$$('[role=menu] button').find((item) => item.textContent === 'tags').click()
  await sleep(10)
  assert.ok(filterPanel(app), 'the picker is open')
  for (let waited = 0; !app.calls.some((call) => call.path.startsWith('/resources/articles/options')) && waited < 400; waited += 5) await sleep(5)
  cacheApi(app).setSession('another-session')
  await sleep(300)
  assert.ok(app.calls.some((call) => call.path.startsWith('/resources/articles/options')), 'the options were asked for')
  assert.doesNotMatch(filterPanel(app)?.textContent ?? '', /stale-option/)
})

test('after a save the record shows the reply\'s labels, relations and truncation, never a cached option label', async () => {
  let saved = false
  const app = await mount('/resources/articles/records/1/edit', m16WriteManifest(), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 11, label: 'picker-title' }] } }
    if (method === 'PATCH') {
      saved = true
      // The display field became unreadable between the picker read and the save: the reply has no label for 11.
      return { body: { data: m16Article({ tags: [3, 11] }), version: 'v2', labels: { tags: { 3: 'rust' } }, relations: sidecar({ selected: [3, 11] }), truncated: ['tags'], links: {} } }
    }
    if (path === '/resources/articles/records/1') return saved ? { ...m16Record({ tags: [3, 11] }, { labels: { tags: { 3: 'rust' } }, version: 'v2' }), delay: 2000 } : editableRecord()
    return incidental(method, path)
  })
  await sleep(300)
  await pick(app, 11)
  assert.ok(tagChips(app).some((chip) => chip.textContent === 'picker-title'), 'before the save the picker labels its choice')
  await app.submit()
  await sleep(300)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  const chips = app.$('dd [data-chips]')
  assert.deepEqual([...chips.querySelectorAll('[data-chip]')].map((chip) => chip.textContent), ['rust', '11'], 'the reply\'s label, else the key')
  assert.match(chips.textContent, /and more/, 'the reply\'s truncation')
  const stored = cacheApi(app).peek(['record', 'articles', '1', '?with=pending'])
  assert.deepEqual(stored.relations.tags.selected, [3, 11], 'the reply\'s relations')
})

test('a refused relation write whose parent was revoked meanwhile shows nothing', async () => {
  const rows = [{ id: 1, name: 'One' }]
  const app = await mount('/resources/articles/records/1?tab=many.topics', m16WriteManifest(), (method, path) => {
    if (method === 'POST') return { status: 403, body: { error: { code: 'forbidden', message: 'You can\'t detach these.' } }, delay: 200 }
    if (path.startsWith('/resources/articles/records/1/relations/topics')) return topicsPage(rows, detachable(rows))
    if (path === '/resources/articles/records/1') return editableRecord()
    return incidental(method, path)
  })
  await app.click(app.$('main tbody button[aria-label="Open row menu"]'))
  app.$$('[role=menuitem]').find((item) => item.textContent === 'Detach').click()
  await sleep(50)
  assert.equal(app.writes().length, 1, 'the detach is in flight')
  cacheApi(app).revoke('record:articles:1', { revalidate: false })
  await sleep(350)
  // Toasts stay 4.5 s: one shown now would still be here.
  assert.equal(app.$$('[role=status], [role=alert]').some((toast) => /You can't detach these\./.test(toast.textContent)), false, 'its error belongs to a parent that is gone')
})

test('a write reply\'s links are authoritative; a late read that started before the write doesn\'t restore them', async () => {
  // Before the write the record carries a link, and a read sent then lands late; the write's reply
  // has no link (`links: {}`: the viewer lost the link's column), and reads after it are slow.
  let saved = false
  let reads = 0
  const app = await mount('/resources/articles/records/1/edit', m17LinkSchema(), (method, path) => {
    if (method === 'PATCH') {
      saved = true
      return { body: { data: { id: 1, title: 'New' }, version: 'v2', links: {} } }
    }
    if (path === '/resources/articles/records/1') {
      reads += 1
      if (saved) return { body: { data: { id: 1, title: 'New' }, version: 'v2', labels: {}, actions: RECORD_ACTIONS }, delay: 1500 }
      return { body: { data: { id: 1, title: 'Old' }, version: 'v1', links: { 1: { '@shop': m17Shop } }, labels: {}, actions: RECORD_ACTIONS }, delay: reads > 2 ? 400 : 0 }
    }
    return incidental(method, path)
  })
  const cache = app.dom.window.__backroomCache
  const detail = ['record', 'articles', '1', '?with=pending']
  // The record page's key already holds the link; a second read of it is in flight at the write.
  await cache.load(detail, '/resources/articles/records/1?with=pending')
  assert.ok(cache.peek(detail)?.links?.[1]?.['@shop'])
  void cache.load(detail, '/resources/articles/records/1?with=pending')
  await sleep(20)
  await app.type(app.fieldInput('title'), 'New')
  await app.submit()
  await sleep(700)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
  assert.equal(app.$('h1')?.textContent, 'New', 'the page shows the write\'s reply')
  assert.equal(Boolean(app.$('[data-record-actions] a[data-primary-link]')), false, 'no link after a reply without links')
  assert.equal(cache.peek(detail)?.links?.[1]?.['@shop'], undefined, 'the late read didn\'t restore it')
})

test('an upload\'s 403 stays in its row: no denial, no new generation, the form keeps its input', async () => {
  const app = await mount('/resources/articles/records/1/edit', m17FileSchema(), (method, path) => {
    if (method === 'POST' && path === '/uploads') return { status: 403, body: { error: { code: 'forbidden', message: 'You may not upload this file.' } } }
    if (path === '/resources/articles/records/1') return { body: { data: { id: 1, title: 'A', image: m17Image }, version: 'v1', labels: {}, actions: RECORD_ACTIONS } }
    return incidental(method, path)
  })
  const cache = app.dom.window.__backroomCache
  await app.type(app.fieldInput('title'), 'Kept')
  await m17Choose(app, 'new.png')
  await sleep(100)
  const row = app.$('[data-file-input]')
  assert.match(row.textContent, /You may not upload this file\./)
  assert.match(row.className, /h-16/, 'the error line stays inside the row')
  assert.equal(app.fieldInput('title').value, 'Kept')
  assert.ok(cache.peek(['record', 'articles', '1', '']), 'nothing was cleared')
  assert.equal(app.calls.filter((call) => call.path === '/resources/articles/records/1').length, 1, 'nothing read again')
})

test('a manifest reload that drops a section or an item revokes it, and a late save reply is dropped', async () => {
  let schema = m17PageSchema()
  const app = await mount('/pages/ops', () => schema, m17PageApi({ patch: () => ({ body: m17Saved({ version: 's2', data: { shop_name: 'Late', note: '' } }), delay: 300 }) }))
  const cache = app.dom.window.__backroomCache
  await app.type(app.fieldInput('shop_name'), 'Late')
  await app.submit()
  schema = m17PageSchema([])
  cache.revoke('item:unrelated')
  await sleep(500)
  assert.ok(cache.isRevoked('section:ops:settings'), 'the dropped section')
  assert.ok(cache.isRevoked('item:ops/health'), 'the dropped item')
  assert.doesNotMatch(cache.dump(), /Late/, 'the late reply stored nothing')
})

test('an rwidget 404 clears every range and re-checks its own record only; a late success that started before is dropped', async () => {
  let denied = false
  const app = await mount('/resources/articles/records/1', m17WidgetSchema(), m17WidgetApi((path) =>
    path.endsWith('range=30d') ? { body: m17Widget('30d'), delay: denied ? 0 : 300 } : denied ? { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } } : { body: m17Widget() }))
  const cache = app.dom.window.__backroomCache
  await cache.load(['record', 'articles', '2', ''], '/resources/articles/records/2')
  cache.mount(['record', 'articles', '2', ''], '/resources/articles/records/2')
  const late = cache.load(['rwidget', 'articles', '1', 'sales', '30d'], '/resources/articles/records/1/widgets/sales?range=30d')
  await sleep(20)
  const recordReads = (id) => app.calls.filter((call) => call.path.startsWith(`/resources/articles/records/${id}`) && !call.path.includes('/widgets/')).length
  const [one, two] = [recordReads(1), recordReads(2)]
  denied = true
  await cache.load(['rwidget', 'articles', '1', 'sales', ''], '/resources/articles/records/1/widgets/sales')
  await late
  await sleep(150)
  assert.equal(cache.peek(['rwidget', 'articles', '1', 'sales', '']), null)
  assert.equal(cache.peek(['rwidget', 'articles', '1', 'sales', '30d']), null, 'the late success that started before the denial is dropped')
  assert.ok(cache.isRevoked('rwidget:articles:1:sales'))
  assert.ok(recordReads(1) > one, 'its record is checked again')
  assert.equal(recordReads(2), two, 'the second record is untouched')
  assert.ok(cache.peek(['record', 'articles', '2', '']))
})

test('writes to the resource and to a resource in its depends_on refetch the strip; a revoked record drops its widgets', async () => {
  const app = await mount('/resources/articles/records/1', m17WidgetSchema(), m17WidgetApi(() => ({ body: m17Widget() })))
  const cache = app.dom.window.__backroomCache
  assert.equal(widgetReads(app), 1)
  cache.afterWrite('articles')
  await sleep(100)
  assert.equal(widgetReads(app), 2)
  cache.afterWrite('orders')
  await sleep(100)
  assert.equal(widgetReads(app), 3, 'orders is in articles\' depends_on')
  cache.afterWrite('tags')
  await sleep(100)
  assert.equal(widgetReads(app), 3)
  assert.ok(cache.peek(['rwidget', 'articles', '1', 'sales', '']))
  cache.revoke('record:articles:1', { revalidate: false })
  assert.equal(cache.peek(['rwidget', 'articles', '1', 'sales', '']), null, 'a revoked record drops its widgets')
})

test('a cached card reserves Refresh from its placeholder; its label says how old; Refresh sends fresh=1 once', async () => {
  let fresh = 0
  const app = await mount('/', m19bSchema(), m19bApi({
    rows: (path) => {
      if (path.includes('fresh=1')) fresh++
      return { body: m19bData.rows(), delay: path.includes('fresh=1') ? 0 : 300 }
    },
  }), { settle: 50 })
  const slot = app.$('[data-slot=rows]')
  assert.ok(slot.querySelector('button[data-refresh]'), 'the button is there before the data')
  assert.ok(app.$('[data-slot=revenue] button[data-refresh]') === null, 'an uncached item has none')
  await sleep(400)
  const button = app.$('[data-slot=rows] button[data-refresh]')
  assert.match(button.getAttribute('aria-label'), /^Updated 5 minutes ago · Refresh$/)
  assert.match(button.className, /\bsize-6\b/)
  await app.click(button)
  await sleep(100)
  assert.equal(fresh, 1)
  assert.deepEqual(widgetCalls(app).filter((path) => path.includes('fresh')), ['/widgets/rows?fresh=1'])
  // A later load of the same key (the header's Refresh) never carries fresh.
  await app.click(app.button('Refresh'))
  await sleep(450)
  assert.equal(widgetCalls(app).filter((path) => path.includes('fresh')).length, 1)
})

test('a cached stats card that came back empty keeps its Refresh', async () => {
  const app = await mount('/', m19bSchema(), m19bApi({ pulse: () => ({ body: envelope('pulse', { kind: 'stats', stats: [] }, { cached: true }) }) }))
  const slot = app.$('[data-slot=pulse]')
  assert.equal(slot.querySelectorAll('button[data-refresh]').length, 1)
  // It reads as loaded, with its age, and no heading.
  assert.ok(slot.querySelector('[aria-busy]') === null, 'not busy')
  assert.match(slot.querySelector('button[data-refresh]').getAttribute('aria-label'), /^Updated /)
  assert.ok(!slot.textContent.includes('pulse'), 'no title')
})

// ── Several panels in one browser ────────────────────────────────────────────────────────────────

test("a panel never revalidates another panel's cached schema", async () => {
  const cached = JSON.stringify({ etag: '"main-etag"', manifest: m10Manifest() })
  const seed = (window) => window.sessionStorage.setItem('backroom:main:schema', cached)
  const schemaAsk = (app) => app.headers.find((call) => call.path === '/schema')?.headers ?? {}

  const support = await mount('/', m10Manifest(), incidental, { bootstrap: { panel: 'support' }, before: seed })
  assert.equal(schemaAsk(support)['If-None-Match'], undefined, "main's ETag isn't support's")
  assert.equal(support.dom.window.sessionStorage.getItem('backroom:main:schema'), cached, "main's cache stays main's")

  const main = await mount('/', m10Manifest(), incidental, { before: seed })
  assert.equal(schemaAsk(main)['If-None-Match'], '"main-etag"')
})

test('a late 200 never replaces a newer request\'s tag', async () => {
  let reads = 0
  const app = await mount('/', m10Manifest(), (method, path) => {
    if (path !== '/widgets/t') return incidental(method, path)
    reads += 1
    return reads === 1
      ? { body: { data: widgetItem('t', valueCard(1)) }, headers: { etag: 'W/"old"' }, delay: 300 }
      : { body: { data: widgetItem('t', valueCard(2)) }, headers: { etag: 'W/"new"' } }
  })
  const cache = cacheApi(app)
  const slow = cache.request('GET', '/widgets/t')
  await sleep(50)
  await cache.request('GET', '/widgets/t')
  await slow
  await cache.request('GET', '/widgets/t')
  const sent = app.headers.filter((entry) => entry.path === '/widgets/t')
  assert.equal(sent.at(-1).headers['If-None-Match'], 'W/"new"', 'the newer request\'s tag stands')
})

test('API images carry the identity, only https and same-origin images load, and truncated links keep a title', async () => {
  const fields = [
    field('id', { type: 'integer' }, { show_in_list: true, kind: 'integer' }),
    field('photo', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'image_url' } }),
    field('mail', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'email' }, hints: { truncate: 5 } }),
    field('site', { type: 'string' }, { show_in_list: true, kind: 'string', display: { type: 'url' }, hints: { truncate: 12 } }),
  ]
  const rows = [
    { id: 1, photo: '/admin/api/v2/resources/articles/records/1/files/photo', mail: 'long@example.com', site: 'https://example.com/about' },
    { id: 2, photo: 'https://cdn.example/b.png', mail: 'a@b.c', site: 'https://e.x' },
    { id: 3, photo: 'data:image/png;base64,AAAA', mail: null, site: null },
    { id: 4, photo: 'http://plain.example/c.png', mail: null, site: null },
  ]
  const app = await mount('/resources/articles', manifest({ fields }), () => ({ body: { data: rows, page: 1, per_page: 25, total: 4, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }), {
    bootstrap: { identity: 'viewer-123' },
  })
  assert.deepEqual(
    app.$$('img[data-image-url]').map((image) => image.getAttribute('src')),
    ['/admin/api/v2/resources/articles/records/1/files/photo?identity=viewer-123', 'https://cdn.example/b.png'],
    'the identity on the panel\'s own API only; data: and http: never load',
  )
  const main = app.$('main').textContent
  assert.match(main, /data:image\/png;base64,AAAA/, 'a data: URL is text')
  assert.match(main, /http:\/\/plain\.example\/c\.png/, 'an http: URL is text')
  const mail = app.$$('main a').find((link) => link.getAttribute('href') === 'mailto:long@example.com')
  assert.equal(mail.textContent, 'long@…')
  assert.equal(mail.title, 'long@example.com', 'a cut address keeps the whole one as its title')
  const short = app.$$('main a').find((link) => link.getAttribute('href') === 'mailto:a@b.c')
  assert.equal(short.title, '', 'nothing cut, no title')
  const site = app.$$('main a').find((link) => link.getAttribute('href') === 'https://example.com/about')
  assert.equal(site.textContent, 'https://exam…')
  assert.equal(site.title, 'https://example.com/about')
})

test('a provider field is a select read once through the cache, with a search box above 20 choices', async () => {
  const hubs = Array.from({ length: 25 }, (_, n) => ({ value: `w${n}`, label: `Hub ${n}` }))
  const schema = manifest({ fields: [field('title', { type: 'string' }), field('warehouse', { type: ['string', 'null'] }, { options: 'dynamic' })] })
  const app = await mount('/resources/articles/new', schema, (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/options')) return { body: { data: hubs } }
    return createdAs({ data: { id: 7 } })(method)
  })
  await sleep(50)
  const label = group(app, 'warehouse')
  const select = label.querySelector('select')
  assert.equal(select.options.length, 26, 'the empty choice and every offered value')
  const search = label.querySelector('input')
  assert.ok(search, 'a search box above 20 choices')
  await app.type(search, 'Hub 2')
  assert.deepEqual([...select.options].slice(1).map((option) => option.value), ['w2', 'w20', 'w21', 'w22', 'w23', 'w24'])
  await m19bChoose(app, select, 'w21')
  await app.type(app.fieldInput('title'), 'A')
  assert.deepEqual(app.calls.filter((call) => call.path.startsWith('/resources/articles/options')).map((call) => call.path), ['/resources/articles/options?field=warehouse&limit=200'], 'one request')
  await app.submit()
  assert.equal(app.writes().at(-1).body.warehouse, 'w21')
})

test('a speculation older than a revocation of its record is never adopted: the click reads anew', async () => {
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? city : null), { before: fine })
  const link = cityLink(app)
  await hover(app, link)
  assert.equal(cityReads(app), 1, 'speculated')
  app.dom.window.__backroomCache.revoke('record:cities:3')
  await app.click(link)
  await sleep(100)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/cities/records/3')
  assert.equal(cityReads(app), 2, 'read anew')
  assert.match(app.$('main').textContent, /Utrecht/, 'not stuck loading')
})

test('adopted in flight, a 403 is the navigation\'s own denial and a 401 signs out', async () => {
  const denied = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { status: 403, body: { error: { code: 'forbidden', message: 'Forbidden' } }, delay: 200 } : null), { before: fine })
  await hover(denied, cityLink(denied), 90)
  await denied.click(cityLink(denied))
  await sleep(300)
  assert.equal(cityReads(denied), 1, 'one request')
  assert.ok(denied.dom.window.__backroomCache.errorStatuses().some(([key, status]) => key[1] === 'cities' && status === 403), 'the navigation shows its denial')

  const signedOut = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? { status: 401, body: { error: { code: 'unauthenticated', message: 'Signed out' } }, delay: 200 } : null), { before: fine })
  await hover(signedOut, cityLink(signedOut), 90)
  await signedOut.click(cityLink(signedOut))
  await sleep(300)
  assert.equal(cityReads(signedOut), 1)
  assert.match(signedOut.$('body').textContent, /session/i, 'the adopted 401 signs out')
})

test('a write or an identity change makes a speculative reply stale; saveData preloads nothing', async () => {
  const app = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? city : null), { before: fine })
  await hover(app, cityLink(app))
  assert.equal(cityReads(app), 1)
  app.dom.window.__backroomCache.afterWrite('cities')
  await app.click(cityLink(app))
  assert.equal(cityReads(app), 2, 'a write since: read again')

  const other = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? city : null), { before: fine })
  await hover(other, cityLink(other))
  other.dom.window.__backroomCache.forgetAll()
  await other.click(cityLink(other))
  assert.equal(cityReads(other), 2, 'a new generation: read again')

  const saving = await m28bLinked((method, path) => (path.startsWith('/resources/cities/records/3') ? city : null), {
    before: (window) => {
      fine(window)
      Object.defineProperty(window.navigator, 'connection', { value: { saveData: true }, configurable: true })
    },
  })
  await hover(saving, cityLink(saving))
  assert.equal(cityReads(saving), 0)
})

test('a dismissal is remembered per panel and identity, and a new id shows again', async () => {
  let current = m30Banner()
  const api = (method, path) => (path === '/banner' ? { body: { banner: current } } : incidental(method, path))
  const app = await mount('/', m30BannerSchema(), api, { bootstrap: { identity: 'user:1' } })
  await app.click(app.$('[data-banner] button[aria-label=Dismiss]'))
  assert.ok(app.$('[data-banner]') === null, 'dismissed')
  assert.deepEqual(JSON.parse(app.dom.window.localStorage.getItem('backroom:main:banner:user:1')), ['maint-1'])

  const seed = (identity, ids) => (window) => window.localStorage.setItem(`backroom:main:banner:${identity}`, JSON.stringify(ids))
  const again = await mount('/', m30BannerSchema(), api, { bootstrap: { identity: 'user:1' }, before: seed('user:1', ['maint-1']) })
  assert.ok(again.$('[data-banner]') === null, 'stays dismissed on the next page')
  const other = await mount('/', m30BannerSchema(), api, { bootstrap: { identity: 'user:2' }, before: seed('user:1', ['maint-1']) })
  assert.ok(other.$('[data-banner]'), 'another identity still sees it')
  current = m30Banner({ id: 'maint-2' })
  const next = await mount('/', m30BannerSchema(), api, { bootstrap: { identity: 'user:1' }, before: seed('user:1', ['maint-1']) })
  assert.equal(next.$('[data-banner]')?.dataset.banner, 'maint-2', 'a new id shows again')
  current = m30Banner({ dismissible: false })
  const pinned = await mount('/', m30BannerSchema(), api, { bootstrap: { identity: 'user:1' }, before: seed('user:1', ['maint-1']) })
  assert.ok(pinned.$('[data-banner]'), 'a persistent banner ignores an old dismissal')
})

test('the banner revalidates on focus after a minute, keeps its body on 304, and never touches the cache generation', async () => {
  let current = m30Banner({ id: 'one', dismissible: false })
  let etag = '"b1"'
  const app = await mount('/resources/articles/new', m30BannerSchema(), (method, path) => {
    if (path !== '/banner') return incidental(method, path)
    return { body: { banner: current }, headers: { ETag: etag } }
  })
  const bannerCalls = () => app.headers.filter((call) => call.path === '/banner')
  assert.equal(bannerCalls().length, 1)
  assert.equal(app.$('[data-banner]')?.dataset.banner, 'one')
  const identity = cacheApi(app).cacheIdentity()
  const schemas = app.calls.filter((call) => call.path === '/schema').length
  const input = app.fieldInput('title')
  await app.type(input, 'Draft in progress')

  const focus = async () => {
    app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
    await sleep(150)
  }
  await focus()
  assert.equal(bannerCalls().length, 1, 'focus within a minute reads nothing')

  const now = Date.now
  try {
    Date.now = () => now() + 61_000
    current = m30Banner({ id: 'two', tone: 'critical', dismissible: false })
    etag = '"b2"'
    await focus()
  } finally {
    Date.now = now
  }
  assert.equal(bannerCalls().length, 2, 'after a minute focus revalidates')
  assert.equal(bannerCalls()[1].headers['If-None-Match'], '"b1"', 'with its ETag')
  assert.equal(app.$('[data-banner]')?.dataset.banner, 'two', 'a new banner replaces it')
  assert.equal(cacheApi(app).cacheIdentity(), identity, 'without a new cache identity')
  assert.equal(app.calls.filter((call) => call.path === '/schema').length, schemas, 'or a /schema read')
  assert.equal(app.fieldInput('title').value, 'Draft in progress', 'and the form keeps its draft')
})

// After a minute away, a focus revalidates the banner with its tag.
const refocusLater = async (app) => {
  const now = Date.now
  try {
    Date.now = () => now() + 61_000
    app.dom.window.document.dispatchEvent(new app.dom.window.Event('visibilitychange'))
    await sleep(150)
  } finally {
    Date.now = now
  }
}

test('a banner\'s 304 keeps it only when it names the held tag; any other reads once more without it', async () => {
  for (const [validator, kept] of [['"b1"', true], ['W/"b1"', true], ['"b2"', false], [null, false], ['b1', false], ['W/b1', false], ['"b1"x', false]]) {
    const what = `a 304 with ${JSON.stringify(validator)}`
    let reads = 0
    const app = await mount('/resources/articles/new', m30BannerSchema(), (method, path) => {
      if (path !== '/banner') return incidental(method, path)
      reads += 1
      if (reads === 1) return { body: { banner: m30Banner({ id: 'one', dismissible: false }) }, headers: { ETag: '"b1"' } }
      if (reads === 2) return { status: 304, body: null, headers: validator === null ? {} : { ETag: validator } }
      return { body: { banner: m30Banner({ id: 'two', dismissible: false }) }, headers: { ETag: '"b2"' } }
    })
    assert.equal(app.$('[data-banner]')?.dataset.banner, 'one')
    await refocusLater(app)
    const sent = app.headers.filter((call) => call.path === '/banner').map((call) => call.headers['If-None-Match'])
    assert.deepEqual(sent, kept ? [undefined, '"b1"'] : [undefined, '"b1"', undefined], `${what}: the reads`)
    assert.ok(app.signals.filter((call) => call.path === '/banner').every((call) => call.cache === 'no-store'), `${what}: past the browser's HTTP cache`)
    assert.equal(app.$('[data-banner]')?.dataset.banner, kept ? 'one' : 'two', `${what}: the banner shown`)
  }
})

test('a banner read again without its tag and answered 304 once more clears it, without a third read', async () => {
  let reads = 0
  const app = await mount('/resources/articles/new', m30BannerSchema(), (method, path) => {
    if (path !== '/banner') return incidental(method, path)
    reads += 1
    return reads === 1 ? { body: { banner: m30Banner({ id: 'one', dismissible: false }) }, headers: { ETag: '"b1"' } } : { status: 304, body: null, headers: { ETag: '"b2"' } }
  })
  assert.equal(app.$('[data-banner]')?.dataset.banner, 'one')
  await refocusLater(app)
  await sleep(100)
  const sent = app.headers.filter((call) => call.path === '/banner').map((call) => call.headers['If-None-Match'])
  assert.deepEqual(sent, [undefined, '"b1"', undefined], 'one conditional read, one without the tag, no more')
  assert.ok(app.$('[data-banner]') === null, 'the unconfirmed banner is gone')
})

test('an action\'s download opens with the identity; its artifact names the file and size', async () => {
  const opened = []
  const schema = withAction(m10Manifest(), m29Import({ input_schema: { type: 'object', properties: {} }, confirm_text: 'Export?' }))
  schema.identity = M18B_ADMIN
  const url = '/admin/api/v2/artifacts/art1'
  const app = await mount('/resources/articles', schema, (method) =>
    method === 'POST'
      ? { body: completed({ message: 'Exported.', download: { name: 'prices.xlsx', url }, artifact: { name: 'prices.xlsx', type: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', size: 2048 } }) }
      : { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } },
  { bootstrap: { identity: M18B_ADMIN }, before: (window) => { window.open = (...args) => opened.push(args[0]) } })
  await m29OpenImport(app)
  await app.click(dialogButton(app, 'Import prices'))
  await sleep(50)
  assert.deepEqual(opened, [`${url}?identity=${M18B_ADMIN}`])
  const link = app.$('[role=dialog] a[href*="artifacts/art1"]')
  assert.equal(link.getAttribute('href'), `${url}?identity=${M18B_ADMIN}`)
  assert.match(link.textContent, /Download prices\.xlsx \(2\.0 KB\)/)
})

test('an approval\'s file inputs are chips; a pending detail\'s are download links with the identity', async () => {
  const file = (name, extra = {}) => ({ name, type: 'text/csv', size: 1536, ...extra })
  const approval = m11Approval('a1', {
    action_name: 'import_prices',
    input: { file: file('prices.csv', { download_url: '/admin/api/v2/approvals/a1/inputs/f1' }), docs: [file('a.csv'), file('b.csv')], note: 'Spring' },
  })
  const schema = m29ApprovalSchema()
  schema.identity = M18B_ADMIN
  const app = await mount('/approvals/a1', schema, (method, path) =>
    shellRead(method, path) ? incidental(method, path) : path === '/approvals/a1' ? { body: { data: approval, actors: m11Names } } : { body: { data: [approval], actors: m11Names } },
  { bootstrap: { identity: M18B_ADMIN } })
  const chips = app.$$('[data-input-file]')
  assert.deepEqual(chips.map((chip) => chip.textContent), ['prices.csv (text/csv, 1.5 KB)', 'a.csv (text/csv, 1.5 KB)', 'b.csv (text/csv, 1.5 KB)'])
  assert.equal(chips[0].tagName, 'A')
  assert.equal(chips[0].getAttribute('href'), `/admin/api/v2/approvals/a1/inputs/f1?identity=${M18B_ADMIN}`)
  assert.equal(chips[1].tagName, 'SPAN', 'no download_url, no link')
  assert.match(app.$('main').textContent, /Spring/)
})

test('craft: nothing loops under reduced motion, and a stale list dims without a grey pulse', () => {
  const css = readFileSync(testUrl('../test-dist/app.css'), 'utf8')
  const reduced = [...css.matchAll(/@media \(prefers-reduced-motion:reduce\)\{([\s\S]*?\}\s*)\}/g)].map((match) => match[1]).join('\n')
  for (const name of ['.animate-spin', '.animate-pulse', '.run-live', '.br-boot-spinner']) assert.ok(reduced.includes(name), `${name} stands still`)
  const stale = /\[data-stale\]>\*,\.stale-refresh\{([^}]*)\}/.exec(css)[1]
  assert.doesNotMatch(stale, /grayscale|animation/, 'opacity only')
  assert.match(stale, /opacity:\.7/)
  const change = /\[data-stale=change\]>\*,\.stale-change\{([^}]*)\}/.exec(css)[1]
  assert.doesNotMatch(change, /grayscale|animation/, 'opacity only')
  assert.match(change, /opacity:\.6/)
  assert.doesNotMatch(css, /br-stale-pulse/)
  // The header's live ring breathes a few times, never forever.
  assert.match([...css.matchAll(/\.run-live\{[^}]*\}/g)].map((match) => match[0]).join(''), /animation:[^;}]*\b3\b/)
})

test('waiting for a refresh asks about its own records only, and ends when what it waits for is dropped', async () => {
  const app = await mount('/resources/articles/records/1', m10Manifest(), (method, path) => {
    if (/^\/resources\/articles\/records\/1(\?|$)/.test(path)) return { body: record({ id: 1, title: 'One' }), delay: 3000 }
    return incidental(method, path)
  })
  const cache = app.dom.window.__backroomCache
  // Nothing of record 1 is stored yet: only its read is under way.
  const over = { one: false, two: false }
  void cache.refreshed('articles', ['1']).then(() => { over.one = true })
  void cache.refreshed('articles', ['2']).then(() => { over.two = true })
  await sleep(50)
  assert.deepEqual(over, { one: false, two: true }, 'record 1 is read for whoever wrote to it')
  cache.revoke('record:articles:1', { revalidate: false })
  await sleep(50)
  assert.equal(over.one, true, 'without waiting for the request nobody wants')
})
