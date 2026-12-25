// The agent exercise's acceptance test for the board (`exercise/TASK.md`): skipped unless
// `EXERCISE=1`, which `exercise/check` sets. Held orders get their own lane, and each card there
// says why it is held.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { fakePage, mountScreen } from '../_kit/testing.js'
import { openDom } from './support.mjs'

const skip = process.env.EXERCISE === '1' ? false : 'the agent exercise: exercise/check runs it'

let dom
before(async () => {
  if (skip) return
  dom = openDom()
  await import(new URL('../../extensions/ops/board.js', import.meta.url).href)
})
after(() => dom?.cleanup())

const order = (id, status, moves, values = {}) => ({
  id,
  values: { number: `OP-${1000 + id}`, status, customer: 'Pier Nine', warehouse: 'ams', placed_on: '2026-11-02', total_cents: 39800, ...values },
  moves,
})

test('exercise: held orders have their own lane, with the reason on each card', { skip }, async () => {
  const page = fakePage([
    order(10, 'on_hold', [{ action: 'release', label: 'Release' }], { hold_reason: 'Customer asked to wait' }),
    order(4, 'confirmed', [{ action: 'hold', label: 'Hold' }]),
  ])
  const mounted = await mountScreen('ops-board', { mode: 'index', page, context: { resource: 'orders' } })
  const root = mounted.el.shadowRoot
  const lane = root.querySelector('[data-lane="on_hold"]')
  assert.ok(lane !== null, 'an on_hold lane')
  const card = root.querySelector('[data-id="10"]')
  assert.ok(card !== null && card.closest('[data-lane]') === lane, 'the held order is in the on_hold lane')
  assert.match(card.textContent, /Customer asked to wait/)
  assert.ok(card.querySelector('[data-action="release"]') !== null, 'its release move')
  assert.ok(root.querySelector('[data-id="4"]').closest('[data-lane]') === root.querySelector('[data-lane="confirmed"]'))
  mounted.unmount()
})
