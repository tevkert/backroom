// The review (`extensions/ops/review.js`) through the kit's harness: the note's image and link
// come only from the snapshot's `fileUrl` (a PDF gets the link alone; a viewer the helper answers
// `null` gets neither), a record that can't be read draws nothing of it, and actions report.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { fakeRecord, mountScreen, scenario } from '../_kit/testing.js'
import { openDom, until } from './support.mjs'

const TAG = 'ops-review'

let dom
before(async () => {
  dom = openDom()
  await import(new URL('../../extensions/ops/review.js', import.meta.url).href)
})
after(() => dom.cleanup())

const NOTE = '/admin/api/v2/resources/orders/records/6/files/delivery_note'

const order = (values = {}, options = {}) =>
  fakeRecord(
    {
      number: 'OP-1006', status: 'confirmed', customer: 'Delta Hardware', product_id: 3, quantity: 2, warehouse: 'rtm', total_cents: 39800,
      delivery_note: { name: 'delivery-note-OP-1006.png', type: 'image/png', size: 336, version: 'f1' },
      ...values,
    },
    { id: 6, labels: { product_id: { 3: 'Label printer' } }, files: { delivery_note: NOTE }, actions: [{ action: 'dispatch', label: 'Dispatch', result: { kind: 'done', outcome: { status: 'pending_approval' } } }], ...options },
  )
const mount = (detail) => mountScreen(TAG, { mode: 'detail', detail, context: { resource: 'orders' } })
const root = (mounted) => mounted.el.shadowRoot

test('1. an image note: the image and its download link, both from fileUrl', async () => {
  const mounted = await mount(order())
  assert.equal(mounted.readied, true)
  assert.equal(root(mounted).querySelector('img').getAttribute('src'), NOTE)
  assert.equal(root(mounted).querySelector('[data-part="download"]').getAttribute('href'), `${NOTE}?download=1`)
  assert.match(root(mounted).textContent, /Label printer/)
  assert.match(root(mounted).textContent, /€398\.00/)
  mounted.unmount()
})

test('2. a PDF note gets the link alone', async () => {
  const mounted = await mount(order({ delivery_note: { name: 'note.pdf', type: 'application/pdf', size: 900, version: 'f1' } }))
  assert.ok(root(mounted).querySelector('img') === null)
  assert.equal(root(mounted).querySelector('[data-part="download"]').getAttribute('href'), `${NOTE}?download=1`)
  mounted.unmount()
})

test('3. a viewer the helper answers null for (a dispatcher, an admin viewing as one) gets neither', async () => {
  // The value is still in the snapshot; only `fileUrl` says whether this viewer may open it.
  const viewing = await mount(order({}, { files: {} }))
  assert.ok(root(viewing).querySelector('img') === null)
  assert.ok(root(viewing).querySelector('a') === null)
  assert.match(root(viewing).textContent, /No delivery note you can open\./)
  viewing.unmount()
  const dina = await mount(scenario(order(), 'restricted', ['delivery_note']))
  assert.ok(root(dina).querySelector('img') === null)
  assert.match(root(dina).textContent, /No delivery note you can open\./)
  dina.unmount()
})

test('4. a record that can\'t be read draws nothing of it', async () => {
  const mounted = await mount(fakeRecord(null, { state: 'error', error: { code: 'not_found', message: 'Not found.' } }))
  assert.doesNotMatch(root(mounted).textContent, /OP-|Delivery note/)
  mounted.unmount()
  const loading = await mount(scenario(order(), 'pending'))
  assert.match(root(loading).textContent, /Loading/)
  loading.unmount()
})

test('5. an action reports its outcome; the review never re-reads itself', async () => {
  const detail = order({}, { pending: 1 })
  const mounted = await mount(detail)
  assert.match(root(mounted).textContent, /1 request waits\./)
  root(mounted).querySelector('[data-action="dispatch"]').click()
  await until(() => root(mounted).querySelector('[role="status"]').textContent !== '', 'the outcome')
  assert.equal(root(mounted).querySelector('[role="status"]').textContent, 'Waiting for approval.')
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})

test('6. an action that lost the race to another person\'s says where the order is now', async () => {
  const lost = { kind: 'done', outcome: { status: 'completed', result: { updated: 0, total: 1, status: 'cancelled' } } }
  const mounted = await mount(order({}, { actions: [{ action: 'dispatch', label: 'Dispatch', result: lost }] }))
  root(mounted).querySelector('[data-action="dispatch"]').click()
  await until(() => root(mounted).querySelector('[role="status"]').textContent !== '', 'the outcome')
  assert.equal(root(mounted).querySelector('[role="status"]').textContent, 'Not moved: the order is now cancelled.')
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})
