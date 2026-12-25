// The pricing group (`extensions/ops/pricing.js`) through the kit's harness: every entry and its
// errors, "% off" setting the sale price's text, read-only entries, and no members at all.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { fakeForm, mountForm, scenario } from '../_kit/testing.js'
import { openDom } from './support.mjs'

const TAG = 'ops-pricing'

let dom
before(async () => {
  dom = openDom()
  await import(new URL('../../extensions/ops/pricing.js', import.meta.url).href)
})
after(() => dom.cleanup())

const decimal = { type: ['string', 'null'], 'x-admin': { kind: 'decimal' } }
const pricing = (entries = {}) =>
  fakeForm({
    price: { label: 'Price', value: '229.00', schema: { type: 'string', 'x-admin': { kind: 'decimal' } }, required: true, ...entries.price },
    sale_price: { label: 'Sale price', value: null, schema: decimal, ...entries.sale_price },
    sale_ends_on: { label: 'Sale ends on', value: null, schema: { type: ['string', 'null'], format: 'date' }, ...entries.sale_ends_on },
  })
const mount = (form) => mountForm(TAG, { form, context: { resource: 'products', mode: 'edit', recordId: '3', binding: 'pricing' } })
const root = (mounted) => mounted.el.shadowRoot
const input = (mounted, name) => root(mounted).querySelector(`[data-field="${name}"]`)
const percent = (mounted) => root(mounted).querySelector('[data-part="percent"]')

test('1. an admin\'s entries: values, labels, "% off" from the two prices, errors drawn', async () => {
  const form = pricing({ sale_price: { value: '199.00', errors: [{ path: [], message: 'Must be below the price.' }] } })
  const mounted = await mount(form)
  assert.equal(input(mounted, 'price').value, '229.00')
  assert.equal(input(mounted, 'sale_price').value, '199.00')
  assert.equal(percent(mounted).value, '13.1')
  assert.equal(root(mounted).querySelector('#sale_price-error').textContent, 'Must be below the price.')
  assert.equal(input(mounted, 'sale_price').getAttribute('aria-invalid'), 'true')
  assert.equal(mounted.el.form.fields.price.writable, true)
  mounted.unmount()
})

test('2. typing "% off" sets the sale price\'s text, to the cent', async () => {
  const form = pricing()
  const mounted = await mount(form)
  percent(mounted).value = '10'
  percent(mounted).dispatchEvent(new window.Event('input', { bubbles: true }))
  assert.deepEqual(form.calls.filter((call) => call.method === 'setDraft').map((call) => [call.name, call.value]), [['sale_price', '206.10']])
  mounted.unmount()
})

test('3. a sales person\'s entries are all read-only', async () => {
  const mounted = await mount(scenario(pricing({ sale_price: { value: '199.00' } }), 'restricted'))
  for (const name of ['price', 'sale_price', 'sale_ends_on']) assert.equal(input(mounted, name).disabled, true, name)
  assert.equal(percent(mounted).disabled, true)
  mounted.unmount()
})

test('4. a viewer who reads no price gets no member drawn', async () => {
  const mounted = await mount(scenario(pricing(), 'missing', ['price', 'sale_price', 'sale_ends_on']))
  const shown = [...root(mounted).querySelectorAll('label')].filter((row) => !row.hidden)
  assert.equal(shown.length, 0)
  mounted.unmount()
})

test('5. focus lands on a writable member\'s input, never on a read-only one', async () => {
  const mounted = await mount(pricing())
  assert.equal(mounted.el.focusField('sale_price', []), true)
  assert.ok(root(mounted).activeElement === input(mounted, 'sale_price'))
  mounted.unmount()
  const locked = await mount(scenario(pricing(), 'restricted'))
  assert.equal(locked.el.focusField('sale_price', []), false)
  locked.unmount()
})
