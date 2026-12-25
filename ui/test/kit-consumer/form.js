// A form element on the kit: a typed field map, so a misspelled member or field fails to compile,
// and a toast as the dispatch board sketch sends one.
import { defineFormElement, h } from '/vendor/backroom/kit/v1/kit.js'

/**
 * @typedef {{ price: string | null, sale_price: string | null, quantity: number | { readonly digits: string } }} Pricing
 */

/** @type {import('../../test-dist/kit/v1/abi.js').FormElementSpec<{ compact: boolean }, Pricing>} */
const spec = {
  props: ['compact'],
  ready: 'manual',
  render(el, { first }) {
    const { fields, set, setDraft, reset } = el.form
    const price = fields.price
    if (first) el.shadowRoot.append(h('input', { id: 'price', oninput: (/** @type {Event} */ e) => setDraft('price', /** @type {HTMLInputElement} */ (e.target).value) }))
    /** @type {string} */
    const label = price?.label ?? ''
    /** @type {boolean} */
    const writable = Boolean(price?.writable && !el.form.busy && !el.form.readOnly)
    /** @type {string | null} */
    const draft = fields.sale_price?.draft ?? null
    /** @type {import('../../test-dist/kit/v1/abi.js').FormResult} */
    const result = set('quantity', 3n)
    if (!result.ok) {
      /** @type {'stale' | 'unavailable' | 'read_only' | 'busy' | 'not_writable' | 'invalid_value' | 'lossy'} */
      const code = result.code
      void code
    }
    reset('sale_price')
    void el.form.options('sale_price', '').then((reply) => (reply.ok ? reply.choices.map((choice) => choice.label) : reply.code))
    /** @type {string | null} */
    const binding = el.context.binding
    /** @type {'create' | 'edit'} */
    const mode = el.context.mode
    el.host.toast({ message: `Moved: ${label} ${writable} ${draft} ${binding} ${mode} ${el.compact}` })
    el.form.ready()
    el.form.decline('not this one')
  },
  focus(el, name) {
    /** @type {'price' | 'sale_price' | 'quantity'} */
    const field = name
    const control = el.shadowRoot.getElementById(field)
    control?.focus()
    return el.shadowRoot.activeElement === control
  },
}
defineFormElement('consumer-form', spec)

/** @param {HTMLElement & import('../../test-dist/kit/v1/abi.js').FormElementMethods} el */
export function focusIn(el) {
  /** @type {boolean | undefined} */
  const landed = el.focusField?.('price', [])
  return landed
}
