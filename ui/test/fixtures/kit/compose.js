// The Order Operations composer sketch the form interface was designed against, as written there:
// a form element over a product, a quantity and a warehouse, with an estimate from an authorized read.
import { defineFormElement, h } from '/vendor/backroom/kit/v1/kit.js'

// Per instance: one tab may hold a create composer and another an edit composer.
const states = new WeakMap()
const stateOf = (el) => {
  let state = states.get(el)
  if (!state) states.set(el, (state = { warehouses: [], asked: 0, prices: new Map() }))
  return state
}
// A key or an integer as text: `{ digits }` for one beyond 2^53, else the value itself.
const text = (value) => (value == null ? '' : String(value.digits ?? value))

defineFormElement('ops-compose', {
  render(el, { first, signal }) {
    const { fields: f, set, setDraft } = el.form
    const root = el.shadowRoot
    if (first) {
      root.append(
        h('label', null, 'Product', h('input', { id: 'product', role: 'combobox', autocomplete: 'off', oninput: (e) => search(el, e.target.value) })),
        h('ul', { id: 'choices', role: 'listbox' }),
        h('label', null, 'Quantity', h('input', { id: 'quantity', inputmode: 'numeric', oninput: (e) => setDraft('quantity', e.target.value) })),
        h('label', null, 'Warehouse', h('select', { id: 'warehouse', onchange: (e) => {
          // The option's text is only a lookup: hand back the choice's own value (an exact key stays exact).
          const choice = stateOf(el).warehouses.find((c) => text(c.value) === e.target.value)
          set('warehouse', choice ? choice.value : undefined)
        } })),
        h('output', { id: 'estimate' }),
      )
      void loadWarehouses(el, signal)
    }
    const product = f.product_id
    const p = root.getElementById('product')
    if (root.activeElement !== p) p.value = product?.choiceLabel ?? (product?.value != null ? `#${text(product.value)}` : '')
    p.disabled = !product?.writable
    const quantity = f.quantity
    const q = root.getElementById('quantity')
    if (quantity && root.activeElement !== q) q.value = quantity.draft ?? text(quantity.value)
    q.setAttribute('aria-invalid', String(Boolean(quantity?.errors.length || quantity?.draft != null)))
    const w = root.getElementById('warehouse')
    w.hidden = !f.warehouse
    if (f.warehouse && root.activeElement !== w) w.value = text(f.warehouse.value)
    void estimate(el, signal)
  },
  focus(el, name) {
    const control = el.shadowRoot.getElementById(name === 'product_id' ? 'product' : name)
    control?.focus()
    return Boolean(control) && el.shadowRoot.activeElement === control
  },
})

async function search(el, term) {
  const reply = await el.form.options('product_id', term)
  if (!reply.ok) return // `stale` after a newer search or a warehouse change: nothing to draw
  el.shadowRoot.getElementById('choices').replaceChildren(...reply.choices.map((c) =>
    h('li', { role: 'option', onclick: () => el.form.set('product_id', c.value) }, c.label)))
}

async function loadWarehouses(el, signal) {
  const reply = await el.form.options('warehouse', '')
  if (!reply.ok || signal.aborted) return
  stateOf(el).warehouses = reply.choices
  const current = text(el.form.fields.warehouse?.value)
  el.shadowRoot.getElementById('warehouse').replaceChildren(h('option', { value: '' }, '—'),
    ...reply.choices.map((c) => h('option', { value: text(c.value), selected: text(c.value) === current }, c.label)))
}

// "Estimate for the base order": product price × quantity, from an authorized product read, one read per product.
async function estimate(el, signal) {
  const { product_id: product, quantity } = el.form.fields
  const out = el.shadowRoot.getElementById('estimate')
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
