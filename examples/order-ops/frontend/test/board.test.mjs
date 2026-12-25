// The board (`extensions/ops/board.js`) through the kit's harness: lanes and page counts, the
// optional warehouse, every move outcome, drops, and the stale and error pages. The board never
// moves a card and never re-reads after a move: the host's next page does both.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { fakePage, mountScreen, scenario } from '../_kit/testing.js'
import { openDom, until } from './support.mjs'

const TAG = 'ops-board'

let dom
before(async () => {
  dom = openDom()
  await import(new URL('../../extensions/ops/board.js', import.meta.url).href)
})
after(() => dom.cleanup())

/** An order's row: its number, status and moves. */
const order = (id, status, moves = [], values = {}) => ({
  id,
  values: { number: `OP-${1000 + id}`, status, customer: 'Pier Nine', warehouse: 'ams', placed_on: '2026-11-02', total_cents: 39800, ...values },
  moves,
})

const page = (rows, options) => fakePage(rows, options)
const mount = (snapshot) => mountScreen(TAG, { mode: 'index', page: snapshot, context: { resource: 'orders' } })
const root = (mounted) => mounted.el.shadowRoot
const lane = (mounted, status) => root(mounted).querySelector(`[data-lane="${status}"]`)
const card = (mounted, id) => root(mounted).querySelector(`[data-id="${id}"]`)
const laneOf = (mounted, id) => card(mounted, id)?.closest('[data-lane]')?.getAttribute('data-lane') ?? null
const line = (mounted) => root(mounted).querySelector('[role="status"]').textContent
const receipts = (mounted) => [...root(mounted).querySelectorAll('.receipts li')].map((item) => item.textContent)
const button = (mounted, id, action) => card(mounted, id).querySelector(`[data-action="${action}"]`)

test('1. four lanes by status, each headed with its page count', async () => {
  const mounted = await mount(page([order(1, 'pending'), order(2, 'pending'), order(4, 'confirmed'), order(11, 'dispatched'), order(14, 'cancelled')]))
  assert.equal(mounted.readied, true)
  const lanes = [...root(mounted).querySelectorAll('[data-lane]')].map((section) => section.getAttribute('data-lane'))
  assert.deepEqual(lanes, ['pending', 'confirmed', 'dispatched', 'cancelled'])
  assert.equal(lane(mounted, 'pending').querySelector('.count').textContent, '2 on this page')
  assert.equal(lane(mounted, 'dispatched').querySelector('.count').textContent, '1 on this page')
  assert.equal(laneOf(mounted, 4), 'confirmed')
  assert.match(card(mounted, 1).querySelector('.meta').textContent, /Pier Nine · ams · 2026-11-02 · €398\.00/)
  card(mounted, 1).querySelector('.number').click()
  assert.deepEqual(mounted.host.navigations, ['/resources/orders/records/1'])
  mounted.unmount()
})

test('2. a viewer without the warehouse gets cards without it', async () => {
  const mounted = await mount(scenario(page([order(1, 'pending')]), 'restricted', ['warehouse']))
  assert.doesNotMatch(card(mounted, 1).querySelector('.meta').textContent, /ams/)
  assert.match(card(mounted, 1).querySelector('.meta').textContent, /Pier Nine/)
  mounted.unmount()
})

test('3. a completed move adds a receipt; the card stays until the next page, and nothing re-reads', async () => {
  const snapshot = page([order(3, 'pending', [{ action: 'confirm', label: 'Confirm' }])])
  const mounted = await mount(snapshot)
  assert.equal(button(mounted, 3, 'confirm').getAttribute('aria-label'), 'Confirm OP-1003')
  button(mounted, 3, 'confirm').click()
  await until(() => receipts(mounted).length === 1, 'the receipt')
  assert.deepEqual(receipts(mounted), ['Confirmed: OP-1003'])
  assert.equal(laneOf(mounted, 3), 'pending', 'the board never moves a card itself')
  assert.equal(mounted.refreshes, 0, 'the host re-reads after a write')
  await mounted.update(page([order(3, 'confirmed', [{ action: 'cancel', label: 'Cancel order' }])]))
  assert.equal(laneOf(mounted, 3), 'confirmed', 'the next page decides')
  assert.deepEqual(receipts(mounted), ['Confirmed: OP-1003'])
  mounted.unmount()
})

test('4. a move waiting for approval: a receipt, and the card stays', async () => {
  const snapshot = page([order(4, 'confirmed', [{ action: 'dispatch', label: 'Dispatch', result: { kind: 'done', outcome: { status: 'pending_approval', approval_id: 'a1' } } }])])
  const mounted = await mount(snapshot)
  button(mounted, 4, 'dispatch').click()
  await until(() => receipts(mounted).length === 1, 'the receipt')
  assert.deepEqual(receipts(mounted), ['Waiting for approval: OP-1004'])
  assert.equal(laneOf(mounted, 4), 'confirmed')
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})

test('5. refused, failed and cancelled moves', async () => {
  const snapshot = page([
    order(5, 'confirmed', [{ action: 'dispatch', label: 'Dispatch' }]),
    order(6, 'confirmed', [{ action: 'cancel', label: 'Cancel order', result: { kind: 'failed', code: 'failed', message: 'The server broke.' } }]),
    order(7, 'confirmed', [{ action: 'cancel', label: 'Cancel order', result: { kind: 'cancelled' } }]),
  ])
  const mounted = await mount(snapshot)
  button(mounted, 7, 'cancel').click()
  await until(() => snapshot.runs.length === 1, 'the cancelled move')
  assert.equal(line(mounted), '')
  assert.deepEqual(receipts(mounted), [])
  button(mounted, 6, 'cancel').click()
  await until(() => line(mounted) !== '', 'the failure')
  assert.equal(line(mounted), 'The server broke.')
  // Another session moved OP-1005 after this page was read.
  const kept = button(mounted, 5, 'dispatch')
  snapshot.retire()
  kept.click()
  await until(() => line(mounted).startsWith('Not moved'), 'the refusal')
  assert.equal(line(mounted), 'Not moved (stale): OP-1005')
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})

test('6. a refused move is a disabled button with its reason', async () => {
  const mounted = await mount(page([order(1, 'pending', [{ action: 'dispatch', label: 'Dispatch', refusal: 'Not confirmed yet.' }, { action: 'confirm', label: 'Confirm' }])]))
  assert.equal(button(mounted, 1, 'dispatch').disabled, true)
  assert.equal(button(mounted, 1, 'dispatch').title, 'Not confirmed yet.')
  assert.equal(button(mounted, 1, 'confirm').disabled, false)
  mounted.unmount()
})

test('7. a drop on a lane runs the move it maps to; a lane the card doesn\'t offer refuses it', async () => {
  const snapshot = page([order(3, 'pending', [{ action: 'confirm', label: 'Confirm' }, { action: 'cancel', label: 'Cancel order' }])])
  const mounted = await mount(snapshot)
  const drag = (target, type) => {
    const event = new window.Event(type, { bubbles: true, cancelable: true })
    target.dispatchEvent(event)
    return event
  }
  drag(card(mounted, 3), 'dragstart')
  const refused = drag(lane(mounted, 'dispatched'), 'dragover')
  assert.equal(refused.defaultPrevented, false, 'dispatch isn\'t offered')
  assert.ok(lane(mounted, 'dispatched').classList.contains('no-drop'))
  const allowed = drag(lane(mounted, 'confirmed'), 'dragover')
  assert.equal(allowed.defaultPrevented, true)
  assert.ok(lane(mounted, 'confirmed').classList.contains('can-drop'))
  drag(lane(mounted, 'confirmed'), 'drop')
  await until(() => snapshot.runs.length === 1, 'the move')
  assert.deepEqual(snapshot.runs.map((run) => [run.id, run.action]), [['3', 'confirm']])
  drag(card(mounted, 3), 'dragstart')
  drag(lane(mounted, 'dispatched'), 'drop')
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.equal(snapshot.runs.length, 1, 'no run for a refused drop')
  mounted.unmount()
})

test('8. a stale page greys the lanes and disables every move; an error page draws an empty board', async () => {
  const fresh = page([order(1, 'pending', [{ action: 'confirm', label: 'Confirm' }])])
  const mounted = await mount(scenario(fresh, 'stale'))
  assert.ok(root(mounted).querySelector('.lanes').classList.contains('stale'))
  assert.equal(button(mounted, 1, 'confirm').disabled, true)
  mounted.unmount()
  const failed = await mount(page([order(1, 'pending')], { state: 'error' }))
  assert.equal(root(failed).querySelectorAll('.card').length, 0)
  assert.equal(root(failed).querySelectorAll('[data-lane]').length, 4)
  failed.unmount()
})

test('9. a move that lost the race to another person\'s says where the order is now, with no receipt', async () => {
  // The run completes, changes nothing and names the status it found.
  const lost = { kind: 'done', outcome: { status: 'completed', result: { updated: 0, total: 1, status: 'cancelled' } } }
  const snapshot = page([order(9, 'confirmed', [{ action: 'dispatch', label: 'Dispatch', result: lost }])])
  const mounted = await mount(snapshot)
  button(mounted, 9, 'dispatch').click()
  await until(() => line(mounted) !== '', 'the outcome')
  assert.equal(line(mounted), 'Not moved: OP-1009 is now cancelled')
  assert.deepEqual(receipts(mounted), [])
  assert.equal(laneOf(mounted, 9), 'confirmed')
  assert.equal(mounted.refreshes, 0, 'the host re-reads after a write')
  mounted.unmount()
})
