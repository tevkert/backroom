// `Order::tracking_number` shown as a carrier would print it: the number in groups of four, in the
// monospace font, with the carrier guessed from its prefix. The edit form keeps its text input: a
// display element changes only how the value reads. Defined only on a kit with `defineDisplay`.
import * as kit from '/vendor/backroom/kit/v1/kit.js'

/** Prefixes the demo's carriers print. */
const CARRIERS = [
  ['TRK-', 'Demo Post'],
  ['1Z', 'UPS'],
  ['JD', 'DHL'],
]

/** The field's own word for nothing (`.empty_label(..)`), else a dash. */
const emptyOf = (schema) => schema?.['x-admin']?.hints?.empty_label ?? '—'

// Its own styles, under its own class names, as `demo-shipment`'s.
const STYLES = `
  :host([data-backroom-display]) { display: inline-block; max-width: 100%; vertical-align: middle; }
  .track { display: inline-flex; align-items: baseline; gap: 0.375rem; }
  .track-number { font-family: var(--font-mono, ui-monospace, monospace); }
  /* Nothing to track reads as every other empty value on the page: a muted dash in the text font. */
  .track-number[data-empty] { font-family: inherit; color: var(--muted-foreground); opacity: 0.6; }
  .track-carrier { border: 1px solid var(--border); border-radius: 9999px; padding: 0 0.375rem; font-size: 0.75em; color: var(--muted-foreground); }
`

const parts = new WeakMap()

if (kit.defineDisplay) {
  kit.defineDisplay('demo-tracking', {
    styles: STYLES,
    render(el, { first }) {
      if (first) {
        const number = kit.h('span', { class: 'track-number' })
        const carrier = kit.h('span', { class: 'track-carrier' })
        parts.set(el, { number, carrier })
        el.shadowRoot.replaceChildren(kit.h('span', { class: 'track' }, number, carrier))
      }
      const { number, carrier } = parts.get(el)
      const value = typeof el.value === 'string' ? el.value : ''
      const known = CARRIERS.find(([prefix]) => value.startsWith(prefix))
      const digits = known ? value.slice(known[0].length) : value
      number.textContent = value ? `${known ? known[0] : ''}${digits.match(/.{1,4}/g)?.join(' ') ?? ''}` : emptyOf(el.schema)
      number.toggleAttribute('data-empty', !value)
      carrier.hidden = !known
      carrier.textContent = known ? known[1] : ''
    },
  })
}
