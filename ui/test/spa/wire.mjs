// SPA tests: the wire contract harness itself.
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import { bundle as contract, check, checkValue, explain } from '../contract.mjs'
import { expect as expectReply, find as findRoute, label as routeLabel } from '../../scripts/contract-routes.mjs'
import { REPORT, approvalView, incidental, mount, named, open, record, sleep, teardown, test, testSources, testUrl } from './harness.mjs'
import { bare, field, isRows, listPage, m10Manifest, manifest, valueCard, widgetItem, widgetSlot, withDashboard } from './fixtures.mjs'

// ── The wire contract harness ──────────────────────────────────────────────────────────────────
// Each of these breaks the contract on purpose and checks that the harness says so.

const m36Schema = () => manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
/** Every request answers an empty list, except the list's rows, which answer `rows`. */
const m36Api = (rows) => (method, path) => (isRows(bare(path)) ? rows : incidental(method, path))
const m36Broken = { status: 500, body: { nope: 1 } }

test('a scripted reply that breaks the contract fails at teardown, after the window closes', async () => {
  const app = await mount('/resources/articles', m36Schema(), m36Api(m36Broken))
  const window = app.dom.window
  assert.throws(() => teardown(true), (error) => {
    assert.match(error.message, /wire contract: 1 scripted reply broke the contract/)
    assert.match(error.message, /GET \/resources\/articles/)
    assert.match(error.message, /status: 500 → ErrorEnvelope/)
    return true
  })
  assert.ok(open === null, 'the window is closed and forgotten')
  assert.ok(!window.document?.body, 'the window is closed')
  // The next mount starts clean.
  await mount('/resources/articles', m36Schema(), m36Api(listPage([])))
  assert.doesNotThrow(() => teardown(true))
})

test('a reply still delayed when the test ends is checked', async () => {
  await mount('/resources/articles', m36Schema(), m36Api({ ...m36Broken, delay: 2000 }), { settle: 0 })
  await sleep(300)
  assert.throws(() => teardown(true), /wire contract: 1 scripted reply broke the contract/)
})

test('a second mount fails on the first window\'s violations', async (t) => {
  // A mount's own teardown lists the violations in report mode rather than failing.
  if (REPORT) return t.skip('SPA_CONTRACT=report')
  await mount('/resources/articles', m36Schema(), m36Api(m36Broken))
  await assert.rejects(mount('/resources/articles', m36Schema(), m36Api(listPage([]))), /wire contract: 1 scripted reply broke the contract/)
  assert.ok(open === null, 'the window is closed and forgotten')
})

test('__unchecked exempts a reply, and an unparseable JSON body without it fails', async () => {
  await mount('/resources/articles', m36Schema(), m36Api({ status: 500, body: '{"broken', __unchecked: true /* the marker under test */ }))
  assert.doesNotThrow(() => teardown(true))
  await mount('/resources/articles', m36Schema(), m36Api({ status: 500, body: '{"broken' }))
  assert.throws(() => teardown(true), /unparseable JSON body/)
})

test('each __unchecked reply says why on its own line, and their count is pinned', () => {
  // Any spelling of the key (quoted, an assignment, a space before the colon), but not a read of it.
  const marker = '__unchecked' + `['"]?\\s*[:=]`
  const lines = testSources().split('\n').filter((line) => new RegExp(marker).test(line))
  for (const line of lines) assert.ok(new RegExp(marker + '[^,}]*/\\*[^*]+\\*/').test(line), `no reason given: ${line.trim()}`)
  assert.equal(lines.length, 10, 'the build notes record the count; update both')
})

test('a reply that isn\'t JSON is left alone', async () => {
  await mount('/resources/articles', m36Schema(), m36Api({ status: 500, body: 'upstream down', headers: { 'content-type': 'text/plain' } }))
  assert.doesNotThrow(() => teardown(true))
})

test('a bootstrap override the server would never write fails at teardown', async () => {
  await mount('/resources/articles', m36Schema(), m36Api(listPage([])), { bootstrap: { logoutURL: '/out' } })
  assert.throws(() => teardown(true), (error) => {
    assert.match(error.message, /the bootstrap/)
    assert.match(error.message, /logoutURL/)
    return true
  })
  await mount('/resources/articles', m36Schema(), m36Api(listPage([])), { bootstrap: { logoutUrl: '/out' } })
  assert.doesNotThrow(() => teardown(true), 'the key the server writes passes')
})

test('a record read with ?with=pending is checked as the record route, with pending merged in', async () => {
  await mount('/resources/articles/records/7', m36Schema(), (method, path) => (path === '/resources/articles/records/7' ? { status: 201, body: { data: { id: 7, title: 'x' } } } : incidental(method, path)))
  assert.throws(() => teardown(true), /status 201 not in the contract for GET \/resources\/\{slug\}\/records\/\{id\}/)
})

test('a widget card\'s fault is reported on the card, not on the unions around it', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value')])
  await mount('/', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(1, { extra: 2 })) } } : incidental(method, path)))
  assert.throws(() => teardown(true), (error) => {
    assert.match(error.message, /at: +\/data\/data \(/)
    assert.match(error.message, /'extra' was unexpected/)
    return true
  })
  // A key missing two unions down (the item's data or error, then the card's format) too.
  const broken = checkValue('ItemReply', { data: widgetItem('w', valueCard(1, { format: { type: 'number', decimals: 0 } })) })
  assert.equal(broken?.pointer, '/data/data/format')
  assert.match(broken.message, /required property 'unit'/)
})

test('a scripted Content-Type replaces the default, whatever its case', async () => {
  await mount('/resources/articles', m36Schema(), m36Api({ ...m36Broken, headers: { 'Content-Type': 'application/json; charset=utf-8' } }))
  assert.throws(() => teardown(true), /status: 500 → ErrorEnvelope/)
  await mount('/resources/articles', m36Schema(), m36Api({ status: 500, body: 'upstream down', headers: { 'Content-Type': 'text/plain' } }))
  assert.doesNotThrow(() => teardown(true), 'a reply that isn\'t JSON is still left alone')
})

test('a 204 with a body, a JSON reply of another media type and a method the route lacks all fail', async () => {
  await mount('/resources/articles', m36Schema(), m36Api({ status: 204, body: listPage([]) }))
  assert.throws(() => teardown(true), /a 204 has no body, and the reply scripts one/)
  await mount('/resources/articles', m36Schema(), m36Api({ ...m36Broken, headers: { 'content-type': 'application/problem+json' } }))
  assert.throws(() => teardown(true), /status: 500 → ErrorEnvelope/)
  // The SPA never sends one, so the check is asked directly.
  const broken = check({ apiBase: '/admin/api/v2', method: 'DELETE', url: '/admin/api/v2/schema', status: 200, contentType: 'application/json', text: '{}' })
  assert.equal(broken?.message, 'status 200 not in the contract for DELETE (no such method)')
})

test('a failure a level into the body explains it better than one at the root', () => {
  const broken = check({ apiBase: '/admin/api/v2', method: 'GET', url: '/admin/api/v2/widgets/w', status: 500, contentType: 'application/json', text: '{"data":{"wrong":1}}' })
  assert.equal(broken?.def, 'ItemErrorReply')
  assert.equal(broken.pointer, '/data')
})

test('two branches of a oneOf that both match are reported on the union', () => {
  // Ajv's error for a value that matches more than one branch: no single branch is to blame.
  const union = contract.$defs.ItemResult
  const value = { data: { wrong: 1 } }
  const top = { keyword: 'oneOf', instancePath: '', schemaPath: '#/oneOf', params: { passingSchemas: [0, 1] }, message: 'must match exactly one schema in oneOf', schema: union.oneOf, parentSchema: union, data: value }
  assert.ok(explain([top]) === top)
})

test('a pending approval the record merges in is checked, even one missing a key', async () => {
  const { approver_roles: _, ...incomplete } = approvalView()
  await mount('/resources/articles/records/7', m36Schema(), (method, path) => {
    if (path === '/resources/articles/records/7') return { body: record({ id: 7, title: 'x' }) }
    if (path.startsWith('/approvals?')) return { body: named([incomplete]) }
    return incidental(method, path)
  })
  assert.throws(() => teardown(true), (error) => {
    assert.match(error.message, /GET \/resources\/articles\/records\/7\?with=pending/)
    assert.match(error.message, /approver_roles/)
    return true
  })
})

test('the SPA\'s matcher agrees with the shared route vectors', () => {
  const vectors = JSON.parse(readFileSync(testUrl('../../crates/backroom-contract/route_vectors.json'), 'utf8'))
  for (const vector of vectors) {
    const found = findRoute(contract, vector.method, vector.path, vector.mount)
    const got = found.skip ? 'skip' : found.entry ? routeLabel(found.entry) : found.methodNotAllowed ? '405' : null
    assert.equal(got, vector.expect, `${vector.method} ${vector.path} (${vector.mount})`)
    if (vector.status) assert.deepEqual(expectReply(contract, found.entry, vector.status, vector.mount)?.defs ?? null, vector.defs, `${vector.method} ${vector.path} (${vector.mount}) ${vector.status}`)
  }
})

test('the shipped bundle carries no contract text', (t) => {
  // The test build always exists (this suite runs it); the production build only after `npm run build`.
  const builds = [testUrl('../test-dist/app.js'), testUrl('../../crates/backroom/dist/app/app.js')]
  const present = builds.filter((url) => existsSync(url))
  if (present.length < builds.length) t.diagnostic('no production build in crates/backroom/dist/app: run `npm run build` to check it too')
  for (const url of present) {
    const shipped = readFileSync(url, 'utf8')
    assert.equal(shipped.includes('x-routes'), false, url.pathname)
    assert.equal(shipped.includes('unevaluatedProperties'), false, url.pathname)
  }
})
