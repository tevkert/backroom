// The interfaces' two sketches, each typed in one line by the aliases `backroom:extension --types`
// wrote for the `orders` fixture (`ui/test/fixtures/types/`): the composer by `CreateSpec`, the
// board by `IndexSpec`. A `scenario` copy keeps its fake's types.
import { defineFormElement, defineScreen, h } from '/vendor/backroom/kit/v1/kit.js'
import { fakeForm, fakePage, fakeRecord, scenario } from '../../test-dist/kit/v1/testing.js'

/** @typedef {import('../fixtures/types/orders.js').CreateSpec} ComposeSpec */
/** @typedef {Parameters<ComposeSpec['render']>[0]} Compose */
/** @typedef {import('../../test-dist/kit/v1/abi.js').FormChoice} Choice */
/** @typedef {import('../../test-dist/kit/v1/abi.js').FormValue | undefined} Value */

// Per instance: one tab may hold a create composer and another an edit composer.
/** @type {WeakMap<object, { warehouses: Choice[], asked: number, prices: Map<string, Promise<unknown>> }>} */
const states = new WeakMap()
/** @param {Compose} el */
const stateOf = (el) => {
  let state = states.get(el)
  if (!state) states.set(el, (state = { warehouses: [], asked: 0, prices: new Map() }))
  return state
}
// A key or an integer as text: `{ digits }` for one beyond 2^53, else the value itself.
/** @param {Value} value */
const text = (value) => (value == null ? '' : typeof value === 'object' ? value.digits : String(value))

/** @type {ComposeSpec} */
const compose = {
  render(el, { first, signal }) {
    const { fields: f, set, setDraft } = el.form
    const root = /** @type {ShadowRoot} */ (el.shadowRoot)
    /** @param {Event} e */
    const typed = (e) => /** @type {HTMLInputElement} */ (e.target).value
    if (first) {
      root.append(
        h('label', null, 'Product', h('input', { id: 'product', role: 'combobox', autocomplete: 'off', oninput: (/** @type {Event} */ e) => search(el, typed(e)) })),
        h('ul', { id: 'choices', role: 'listbox' }),
        h('label', null, 'Quantity', h('input', { id: 'quantity', inputmode: 'numeric', oninput: (/** @type {Event} */ e) => setDraft('quantity', typed(e)) })),
        h('label', null, 'Warehouse', h('select', { id: 'warehouse', onchange: (/** @type {Event} */ e) => {
          // The option's text is only a lookup: hand back the choice's own value (an exact key stays exact).
          const choice = stateOf(el).warehouses.find((c) => text(c.value) === typed(e))
          set('warehouse', choice ? /** @type {string} */ (choice.value) : undefined)
        } })),
        h('output', { id: 'estimate' }),
      )
      void loadWarehouses(el, signal)
    }
    const product = f.product_id
    const p = /** @type {HTMLInputElement} */ (root.getElementById('product'))
    if (root.activeElement !== p) p.value = product?.choiceLabel ?? (product?.value != null ? `#${text(product.value)}` : '')
    p.disabled = !product?.writable
    const quantity = f.quantity
    const q = /** @type {HTMLInputElement} */ (root.getElementById('quantity'))
    if (quantity && root.activeElement !== q) q.value = quantity.draft ?? text(quantity.value)
    q.setAttribute('aria-invalid', String(Boolean(quantity?.errors.length || quantity?.draft != null)))
    const w = /** @type {HTMLSelectElement} */ (root.getElementById('warehouse'))
    w.hidden = !f.warehouse
    if (f.warehouse && root.activeElement !== w) w.value = text(f.warehouse.value)
    void estimate(el, signal)
  },
  focus(el, name) {
    const root = /** @type {ShadowRoot} */ (el.shadowRoot)
    const control = /** @type {HTMLElement | null} */ (root.getElementById(name === 'product_id' ? 'product' : name))
    control?.focus()
    return Boolean(control) && root.activeElement === control
  },
}
defineFormElement('ops-compose', compose)

/** @param {Compose} el @param {string} term */
async function search(el, term) {
  const reply = await el.form.options('product_id', term)
  if (!reply.ok) return // `stale` after a newer search or a warehouse change: nothing to draw
  const list = /** @type {HTMLElement} */ (el.shadowRoot?.getElementById('choices'))
  list.replaceChildren(...reply.choices.map((c) =>
    h('li', { role: 'option', onclick: () => el.form.set('product_id', /** @type {number | string} */ (c.value)) }, c.label)))
}

/** @param {Compose} el @param {AbortSignal} signal */
async function loadWarehouses(el, signal) {
  const reply = await el.form.options('warehouse', '')
  if (!reply.ok || signal.aborted) return
  stateOf(el).warehouses = [...reply.choices]
  const current = text(el.form.fields.warehouse?.value)
  const select = /** @type {HTMLElement} */ (el.shadowRoot?.getElementById('warehouse'))
  select.replaceChildren(h('option', { value: '' }, '—'),
    ...reply.choices.map((c) => h('option', { value: text(c.value), selected: text(c.value) === current }, c.label)))
}

// "Estimate for the base order": product price × quantity, from an authorized product read, one read per product.
/** @param {Compose} el @param {AbortSignal} signal */
async function estimate(el, signal) {
  const { product_id: product, quantity } = el.form.fields
  const out = /** @type {HTMLElement} */ (el.shadowRoot?.getElementById('estimate'))
  const state = stateOf(el)
  const mine = ++state.asked // first, so an earlier read that lands after a clear draws nothing
  if (product?.value == null || quantity?.value == null || quantity.draft != null) return void (out.textContent = '')
  const id = text(product.value)
  if (!state.prices.has(id)) {
    state.prices.set(id, el.host.api(`/resources/products/${encodeURIComponent(id)}?fields=price`)
      .then(async (res) => (res.ok ? (await res.json())?.data?.price : undefined), () => undefined))
  }
  const price = await state.prices.get(id) // absent without price access: no estimate
  if (signal.aborted || mine !== state.asked) return // disconnected, or a newer edit asked again
  out.textContent = typeof price === 'string' ? `Estimate (base order): ${(Number(price) * Number(text(quantity.value))).toFixed(2)}` : ''
}

const LANES = ['placed', 'packed', 'shipped']
/** @type {WeakMap<object, string[]>} */
const receipts = new WeakMap() // per instance: what the last moves did, newest first

/** @type {import('../fixtures/types/orders.js').IndexSpec} */
const board = {
  mode: 'index',
  render(el) {
    const { page, refresh, host } = el
    /** @typedef {(typeof page.rows)[number]} Row */
    /** @param {Row} row @param {Row['moves'][number]} m */
    const move = async (row, m) => {
      /** @type {'ship'} */
      const action = m.action
      void action
      const result = await m.run() // the native modal confirms; a stale card is refused
      if (result.kind === 'cancelled') return
      if (result.kind === 'refused') return host.toast({ message: `Not moved (${result.code}): ${row.values.number}` })
      if (result.kind === 'failed') return host.toast({ message: result.message, tone: 'critical' })
      const said = result.outcome.status === 'pending_approval' ? 'Waiting for approval' : 'Moved'
      receipts.set(el, [`${said}: ${row.values.number}`, ...(receipts.get(el) ?? [])].slice(0, 3))
      refresh() // reconcile against the server, never optimistic
    }
    /** @param {string} status */
    const cards = (status) => page.rows.filter((row) => row.values.status === status).map((row) =>
      h('li', { 'data-id': row.id },
        h('strong', null, String(row.values.number)),
        ...row.moves.map((m) => h('button', { disabled: m.refusal !== null || page.state !== 'ready', title: m.refusal ?? '', onclick: () => move(row, m) }, m.label))))
    el.shadowRoot?.replaceChildren(
      h('p', { role: 'status' }, page.state === 'stale' ? 'Updating…' : `${page.count} orders on this page`),
      h('ul', { 'aria-label': 'Recent moves' }, ...(receipts.get(el) ?? []).map((line) => h('li', null, line))),
      ...LANES.map((status) => h('section', { 'aria-label': status }, h('h2', null, status), h('ul', null, cards(status)))),
    )
  },
}
defineScreen('ops-board', board)

// A `scenario` copy is its fake, typed as the fake is.
/** @type {import('../../test-dist/kit/v1/testing.js').FakeForm<import('../fixtures/types/orders.js').CreateFields>} */
const form = fakeForm({ quantity: { value: 1 } })
const pending = scenario(form, 'pending')
pending.set('quantity', 2)
scenario(form, 'restricted', ['quantity', 'warehouse'])
scenario(form, 'missing', ['product_id'])
/** @type {import('../../test-dist/kit/v1/testing.js').FakePage<import('../fixtures/types/orders.js').IndexValues, import('../fixtures/types/orders.js').RowAction>} */
const page = fakePage([{ id: 1, values: { number: 'A-1' }, moves: [{ action: 'ship' }] }])
/** @type {string | undefined} */
const number = scenario(page, 'missing', ['status']).rows[0].values.number
void number
scenario(page, 'restricted', ['ship', 'placed_on'])
/** @type {'ship'} */
const shipped = scenario(page, 'stale').rows[0].moves[0].action
void shipped
/** @type {import('../../test-dist/kit/v1/testing.js').FakeDetail<import('../fixtures/types/kinds.js').DetailValues, import('../fixtures/types/kinds.js').DetailAction>} */
const detail = fakeRecord(/** @type {Partial<import('../fixtures/types/kinds.js').DetailValues>} */ ({ name: 'A' }), { actions: [{ action: 'inspect' }] })
scenario(detail, 'restricted', ['inspect', 'note'])
scenario(detail, 'pending').fileUrl('note')
// An integer member takes `{ digits }` too, for a value beyond 2^53.
pending.set('quantity', { digits: '9007199254740993' })
// The whole map of a resource's values fits a screen, so a helper may draw any of them.
/** @param {import('../../test-dist/kit/v1/abi.js').DetailScreenProps<import('../fixtures/types/kinds.js').Values, import('../fixtures/types/kinds.js').DetailAction>} props */
export const anyValue = (props) => props.detail.record?.values.name
