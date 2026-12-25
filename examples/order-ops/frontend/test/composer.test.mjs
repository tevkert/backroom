// The composer (the built `composer.js`) through the kit's harness: readiness and declining, the
// product search and its stale replies, draft text, the estimate (its stale read, a viewer without
// prices, a failed read), focus routing, read-only entries and the bundle's size.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { after, before, test } from 'node:test'
import { gzipSync } from 'node:zlib'
import { fakeForm, fakeHost, mountForm, scenario } from '../_kit/testing.js'
import { deferred, openDom, typeInto, until } from './support.mjs'

const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))
const bundle = new URL(`../${pkg.backroom.out}/composer.js`, import.meta.url)
const TAG = 'ops-compose'
/** The largest gzip -9 payload the composer may grow to (React and ReactDOM are most of it). */
const GUARD = 72 * 1024

let dom
before(async () => {
  dom = openDom()
  await import(bundle.href)
})
after(() => dom.cleanup())

const PRODUCTS = [
  { value: 3, label: 'Label printer' },
  { value: 8, label: 'Hand truck' },
]
const WAREHOUSES = [
  { value: 'ams', label: 'Amsterdam hub' },
  { value: 'rtm', label: 'Rotterdam port' },
]

/** An order's form: Ben's create by default (every member writable), with the manifest's schemas. */
function orderForm(values = {}, entries = {}, options = {}) {
  return fakeForm(
    {
      product_id: { label: 'Product', value: values.product_id ?? null, choiceLabel: values.choiceLabel ?? null, schema: { type: ['integer', 'string'], 'x-admin': { kind: 'relation', relation: { target_resource: 'products', display_field: 'name' } } }, required: true, ...entries.product_id },
      quantity: { label: 'Quantity', value: values.quantity ?? null, schema: { type: 'integer', minimum: 1, maximum: 50 }, required: true, ...entries.quantity },
      warehouse: { label: 'Warehouse', value: values.warehouse ?? null, schema: { type: 'string', 'x-admin': { kind: 'string', options: 'dynamic' } }, required: true, ...entries.warehouse },
    },
    {
      options: (name, text) => {
        if (name === 'warehouse') return { ok: true, choices: WAREHOUSES }
        return { ok: true, choices: PRODUCTS.filter((choice) => choice.label.toLowerCase().includes(text.toLowerCase())) }
      },
      ...options,
    },
  )
}

/** A host whose product reads answer `prices` (`id` → price text, or `null` for a reply without one). */
function pricedHost(prices) {
  return fakeHost({
    api: (path) => {
      const id = /\/resources\/products\/records\/(\d+)/.exec(path)?.[1]
      if (id === undefined || !(id in prices)) return undefined
      const price = prices[id]
      return price instanceof Promise ? price.then((text) => ({ data: { price: text } })) : price === null ? { data: { name: 'x' } } : { data: { price } }
    },
  })
}

const root = (mounted) => mounted.el.shadowRoot
const field = (mounted, name) => root(mounted).querySelector(`[data-field="${name}"]`)
const estimate = (mounted) => root(mounted).querySelector('[data-part="estimate"]')?.textContent ?? null

test('1. ready after the first commit; a render that throws declines', async () => {
  const mounted = await mountForm(TAG, { form: orderForm({ product_id: 3, choiceLabel: 'Label printer', quantity: 2, warehouse: 'ams' }), host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  assert.ok(field(mounted, 'quantity') !== null, 'drawn when ready')
  assert.equal(field(mounted, 'product_id').value, 'Label printer')
  assert.equal(field(mounted, 'quantity').value, '2')
  assert.equal(mounted.form.declined, undefined)
  mounted.unmount()

  const broken = await mountForm(TAG, { form: orderForm({}, { quantity: { label: { not: 'text' } } }), host: pricedHost({}) })
  await until(() => broken.form.declined !== undefined, 'decline')
  assert.equal(broken.form.readied, false)
  broken.unmount()
})

test('2. the product search: a choice sets the field; an older search answering late is dropped', async () => {
  const slow = deferred()
  const form = orderForm({}, {}, {
    options: (name, text) => {
      if (name === 'warehouse') return { ok: true, choices: WAREHOUSES }
      if (text === 'l') return slow.promise
      return { ok: true, choices: PRODUCTS.filter((choice) => choice.label.toLowerCase().includes(text)) }
    },
  })
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  const input = field(mounted, 'product_id')
  typeInto(input, 'l')
  typeInto(input, 'hand')
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 1, 'the second search')
  slow.resolve({ ok: true, choices: PRODUCTS })
  await new Promise((resolve) => setTimeout(resolve, 20))
  const options = [...root(mounted).querySelectorAll('[role="option"]')].map((option) => option.textContent)
  assert.deepEqual(options, ['Hand truck'], 'the late reply to "l" is dropped')
  root(mounted).querySelector('[role="option"]').dispatchEvent(new window.MouseEvent('mousedown', { bubbles: true, cancelable: true }))
  assert.deepEqual(form.calls.filter((call) => call.method === 'set').map((call) => [call.name, call.value]), [['product_id', 8]])
  mounted.unmount()
})

test('2b. leaving the product input closes its list, and a search still on its way doesn\'t reopen it', async () => {
  const slow = deferred()
  const form = orderForm({ product_id: 3, choiceLabel: 'Label printer' }, {}, {
    options: (name, text) => {
      if (name === 'warehouse') return { ok: true, choices: WAREHOUSES }
      if (text === 'h') return slow.promise
      return { ok: true, choices: PRODUCTS.filter((choice) => choice.label.toLowerCase().includes(text)) }
    },
  })
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  const input = field(mounted, 'product_id')
  input.focus()
  await until(() => root(mounted).querySelector('[role="listbox"]') !== null, 'the list on focus')
  input.blur()
  await until(() => root(mounted).querySelector('[role="listbox"]') === null, 'the list closed on blur')
  assert.equal(input.getAttribute('aria-expanded'), 'false')
  assert.equal(input.value, 'Label printer', 'the chosen product shows again')
  input.focus()
  typeInto(input, 'h')
  input.blur()
  slow.resolve({ ok: true, choices: PRODUCTS })
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.ok(root(mounted).querySelector('[role="listbox"]') === null, 'the late reply stays closed')
  assert.deepEqual(form.calls.filter((call) => call.method === 'set'), [])
  mounted.unmount()
})

/** Presses `key` in `input`; whether the composer took it (prevented its default). */
const press = (input, key) => !input.dispatchEvent(new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
const active = (mounted) => {
  const id = field(mounted, 'product_id').getAttribute('aria-activedescendant')
  return id === null ? null : root(mounted).getElementById(id)?.textContent ?? `missing #${id}`
}
const listed = (mounted) => root(mounted).querySelector('[role="listbox"]') !== null
const sets = (form) => form.calls.filter((call) => call.method === 'set').map((call) => [call.name, call.value])

test('2c. the product list from the keyboard: the arrows move the active option, Enter chooses it, Escape closes', async () => {
  const form = orderForm()
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  const input = field(mounted, 'product_id')
  input.focus()
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 2, 'the list on focus')
  assert.equal(active(mounted), null, 'no active option until an arrow')
  assert.ok(press(input, 'ArrowDown'))
  await until(() => active(mounted) === 'Label printer', 'the first option active')
  assert.equal(root(mounted).querySelector('#product-0').getAttribute('aria-selected'), 'true')
  press(input, 'ArrowDown')
  await until(() => active(mounted) === 'Hand truck', 'the second option active')
  press(input, 'ArrowDown')
  await until(() => active(mounted) === 'Label printer', 'down from the last wraps to the first')
  press(input, 'ArrowUp')
  await until(() => active(mounted) === 'Hand truck', 'up from the first wraps to the last')
  assert.ok(press(input, 'Enter'), 'Enter is the list\'s')
  await until(() => !listed(mounted), 'the list closed on Enter')
  assert.deepEqual(sets(form), [['product_id', 8]])

  // Escape closes without choosing; an arrow on the closed list opens it again.
  press(input, 'ArrowDown')
  await until(() => listed(mounted), 'ArrowDown opens the list')
  press(input, 'ArrowDown')
  await until(() => active(mounted) !== null, 'an active option')
  press(input, 'Escape')
  await until(() => !listed(mounted), 'the list closed on Escape')
  assert.equal(input.getAttribute('aria-activedescendant'), null)
  assert.deepEqual(sets(form), [['product_id', 8]], 'Escape chose nothing')
  mounted.unmount()
})

test('2d. Tab chooses the active option, or the exact name typed, and otherwise keeps the product', async () => {
  const form = orderForm({ product_id: 3, choiceLabel: 'Label printer' })
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  const input = field(mounted, 'product_id')
  input.focus()
  typeInto(input, 'han')
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 1, 'the search for "han"')
  assert.equal(press(input, 'Tab'), false, 'Tab still moves the focus')
  input.blur()
  await until(() => !listed(mounted), 'closed')
  assert.deepEqual(sets(form), [], 'neither active nor an exact name: the product stays')
  assert.equal(input.value, 'Label printer')

  input.focus()
  typeInto(input, 'Hand Truck')
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 1, 'the search for the whole name')
  press(input, 'Tab')
  input.blur()
  await until(() => !listed(mounted), 'closed')
  assert.deepEqual(sets(form), [['product_id', 8]], 'the exact name, whatever its case')

  input.focus()
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 2, 'the list on focus')
  press(input, 'ArrowUp')
  await until(() => active(mounted) === 'Hand truck', 'the last option active')
  press(input, 'ArrowUp')
  await until(() => active(mounted) === 'Label printer', 'the first option active')
  press(input, 'Tab')
  input.blur()
  await until(() => !listed(mounted), 'closed')
  assert.deepEqual(sets(form), [['product_id', 8], ['product_id', 3]], 'the active option')
  mounted.unmount()
})

test('2e. Tab and Enter while a new search is on its way never pick an option drawn for the last one', async () => {
  const slow = deferred()
  const form = orderForm({}, {}, {
    options: (name, text) => {
      if (name === 'warehouse') return { ok: true, choices: WAREHOUSES }
      if (text.length > 1) return slow.promise
      return { ok: true, choices: PRODUCTS.filter((choice) => choice.label.toLowerCase().includes(text.toLowerCase())) }
    },
  })
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  const input = field(mounted, 'product_id')
  input.focus()
  await until(() => root(mounted).querySelectorAll('[role="option"]').length === 2, 'the list on focus')
  press(input, 'ArrowDown')
  await until(() => active(mounted) === 'Label printer', 'Label printer active')

  typeInto(input, 'Hand truck')
  await until(() => !listed(mounted), 'the last query\'s choices are gone at once')
  assert.equal(input.getAttribute('aria-activedescendant'), null, 'and its active option')
  press(input, 'Enter')
  press(input, 'Tab')
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.deepEqual(sets(form), [], 'nothing picked while the search is on its way')

  slow.resolve({ ok: true, choices: [PRODUCTS[1]] })
  await until(() => active(mounted) === null && root(mounted).querySelectorAll('[role="option"]').length === 1, 'the new choices')
  press(input, 'Tab')
  assert.deepEqual(sets(form), [['product_id', 8]], 'then Tab takes the exact name typed')
  mounted.unmount()
})

test('3. quantity text that isn\'t a number stays a draft, with no estimate', async () => {
  const form = orderForm({ product_id: 3, choiceLabel: 'Label printer', quantity: 2, warehouse: 'ams' })
  const mounted = await mountForm(TAG, { form, host: pricedHost({ 3: '199.00' }) })
  await until(() => estimate(mounted) !== null, 'the estimate')
  const quantity = field(mounted, 'quantity')
  typeInto(quantity, '3x')
  await mounted.update(form)
  assert.deepEqual(form.calls.filter((call) => call.method === 'setDraft').map((call) => [call.name, call.value]), [['quantity', '3x']])
  assert.equal(form.fields.quantity.draft, '3x')
  assert.equal(field(mounted, 'quantity').value, '3x')
  await until(() => estimate(mounted) === null, 'no estimate for a draft')
  mounted.unmount()
})

test('4. the estimate: price × quantity, one read per product; a stale read draws nothing', async () => {
  const slow = deferred()
  const host = pricedHost({ 3: slow.promise, 8: '189.00' })
  const form = orderForm({ product_id: 3, choiceLabel: 'Label printer', quantity: 2, warehouse: 'ams' })
  const mounted = await mountForm(TAG, { form, host })
  await until(() => mounted.form.readied, 'ready')
  // Another product before the first one's price lands.
  form.set('product_id', 8)
  await mounted.update(form)
  await until(() => estimate(mounted) !== null, 'the second product\'s estimate')
  assert.equal(estimate(mounted), 'Estimate for the base order, before discounts: €378.00')
  // Every estimate drawn from here on: a late price drawn and then replaced would still show.
  const drawn = []
  const observer = new window.MutationObserver(() => drawn.push(estimate(mounted)))
  observer.observe(root(mounted), { subtree: true, childList: true, characterData: true })
  slow.resolve('199.00')
  await new Promise((resolve) => setTimeout(resolve, 30))
  observer.disconnect()
  assert.equal(estimate(mounted), 'Estimate for the base order, before discounts: €378.00', 'the first product\'s late price draws nothing')
  assert.ok(!drawn.some((text) => text?.endsWith('€398.00')), `the late price was never drawn: ${drawn.join(' | ')}`)
  form.setDraft('quantity', '3')
  await mounted.update(form)
  await until(() => estimate(mounted)?.endsWith('€567.00'), 'the new quantity')
  const reads = host.calls.filter((call) => call.path.includes('/resources/products/records/8'))
  assert.equal(reads.length, 1, 'one read per product')
  mounted.unmount()
})

test('5. no estimate without a price, or when the read fails', async () => {
  const withoutPrice = await mountForm(TAG, { form: orderForm({ product_id: 3, quantity: 2, warehouse: 'ams' }), host: pricedHost({ 3: null }) })
  await until(() => withoutPrice.form.readied, 'ready')
  await new Promise((resolve) => setTimeout(resolve, 30))
  assert.equal(estimate(withoutPrice), null, 'a viewer without prices gets none')
  withoutPrice.unmount()
  const failing = await mountForm(TAG, { form: orderForm({ product_id: 3, quantity: 2, warehouse: 'ams' }), host: pricedHost({}) })
  await until(() => failing.form.readied, 'ready')
  await new Promise((resolve) => setTimeout(resolve, 30))
  assert.equal(estimate(failing), null, 'a 404 draws none')
  failing.unmount()
})

test('6. errors, the problems line and focus routing land on the composer\'s controls', async () => {
  const form = orderForm(
    { product_id: 3, choiceLabel: 'Label printer', quantity: 80, warehouse: 'ams' },
    { quantity: { errors: [{ path: [], message: 'The quantity must be at most 50.' }] } },
  )
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  assert.equal(root(mounted).querySelector('#quantity-error').textContent, 'The quantity must be at most 50.')
  assert.equal(root(mounted).querySelector('.problems').textContent, 'Problems: Quantity')
  assert.equal(field(mounted, 'quantity').getAttribute('aria-invalid'), 'true')
  assert.equal(mounted.el.focusField('quantity', []), true)
  assert.ok(root(mounted).activeElement === field(mounted, 'quantity'))
  assert.equal(mounted.el.focusField('customer', []), false, 'not the composer\'s')
  mounted.unmount()
})

test('7. a supervisor\'s edit: product and quantity read-only, the warehouse writable, no estimate', async () => {
  const form = scenario(orderForm({ product_id: 3, choiceLabel: 'Label printer', quantity: 2, warehouse: 'ams' }, {}, { mode: 'edit' }), 'restricted', ['product_id', 'quantity'])
  const mounted = await mountForm(TAG, { form, host: pricedHost({ 3: null }), context: { mode: 'edit', recordId: '1' } })
  await until(() => mounted.form.readied, 'ready')
  assert.equal(field(mounted, 'product_id').disabled, true)
  assert.equal(field(mounted, 'quantity').disabled, true)
  await until(() => field(mounted, 'warehouse').options.length === 2, 'the warehouses')
  assert.equal(field(mounted, 'warehouse').disabled, false)
  typeInto(field(mounted, 'warehouse'), 'rtm', 'change')
  assert.deepEqual(form.calls.filter((call) => call.method === 'set').map((call) => [call.name, call.value]), [['warehouse', 'rtm']])
  await new Promise((resolve) => setTimeout(resolve, 30))
  assert.equal(estimate(mounted), null)
  mounted.unmount()
})

test('8. a viewer without the warehouse gets no select; the bundle fits its guard and has no test hook', async () => {
  const form = scenario(orderForm({ product_id: 3, quantity: 2 }), 'missing', ['warehouse'])
  const mounted = await mountForm(TAG, { form, host: pricedHost({}) })
  await until(() => mounted.form.readied, 'ready')
  assert.ok(field(mounted, 'warehouse') === null)
  mounted.unmount()
  const bytes = readFileSync(bundle)
  const gzip = gzipSync(bytes, { level: 9 }).length
  assert.ok(gzip <= GUARD, `composer.js is ${gzip} bytes gzipped, over the ${GUARD}-byte guard`)
  assert.doesNotMatch(bytes.toString('utf8'), /__test|__backroom/)
})
