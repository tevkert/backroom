// The demo's display elements: an order's shipment timeline (the computed `shipment_progress`) and
// its tracking number. A display element only shows a value: nothing in it takes focus, and it
// never stops the row's clicks. These import the kit as a namespace and define themselves only when
// it has `defineDisplay`, so on an older kit the module still links, the demo's other elements still
// define, and these two values show as backroom draws them.
import * as kit from '/vendor/backroom/kit/v1/kit.js'
import { say } from './words.js'

/** The steps of the line, in order; a refund ends it after the last step reached. */
const STEPS = ['placed', 'paid', 'shipped']

/** `{ stage, placed_on, tracking }`, or null for a value of another shape. */
function progress(value) {
  if (!value || typeof value !== 'object') return null
  const { stage, placed_on: placedOn, tracking } = /** @type {Record<string, unknown>} */ (value)
  if (typeof stage !== 'string') return null
  return { stage, placedOn: typeof placedOn === 'string' ? placedOn : null, tracking: typeof tracking === 'string' ? tracking : null }
}

/** The field's own word for nothing (`.empty_label(..)`), else a dash. */
const emptyOf = (schema) => schema?.['x-admin']?.hints?.empty_label ?? '—'

// Its own styles, under its own class names: the demo's shared stylesheet reaches every demo
// element's shadow root, this one's included, so nothing here may share a class with it.
const STYLES = `
  :host([data-backroom-display]) { display: inline-block; max-width: 100%; vertical-align: middle; }
  .ship { display: inline-flex; flex-direction: column; gap: 0.125rem; }
  .ship-line { display: inline-flex; align-items: center; }
  .ship-step { display: inline-flex; align-items: center; gap: 0.25rem; }
  .ship-step + .ship-step::before { content: ''; display: inline-block; width: 1.25rem; height: 2px; margin-right: 0.25rem; background: color-mix(in oklab, var(--muted-foreground) 45%, transparent); }
  .ship-line[data-compact='false'] .ship-step + .ship-step::before { width: 0.75rem; margin-left: 0.25rem; }
  .ship-dot { display: inline-block; width: 0.5rem; height: 0.5rem; border-radius: 9999px; border: 2px solid color-mix(in oklab, var(--muted-foreground) 65%, transparent); }
  .ship-step[data-reached='true'] .ship-dot { border-color: var(--positive); background: var(--positive); }
  .ship-step[data-reached='true'] + .ship-step[data-reached='true']::before { background: var(--positive); }
  .ship-line[data-refunded='true'] .ship-step:last-child .ship-dot { border-color: var(--critical); background: var(--critical); }
  .ship-line[data-refunded='true'] .ship-step:last-child::before { background: var(--critical); }
  .ship-label:empty { display: none; }
  .ship-detail { color: var(--muted-foreground); font-size: 0.875em; }
`

const parts = new WeakMap()

if (kit.defineDisplay) {
  kit.defineDisplay('demo-shipment', {
    styles: STYLES,
    render(el, { first }) {
      if (first) {
        const line = kit.h('span', { class: 'ship-line', role: 'img' })
        const steps = STEPS.map(() => kit.h('span', { class: 'ship-step' }, kit.h('span', { class: 'ship-dot' }), kit.h('span', { class: 'ship-label' })))
        line.append(...steps)
        const detail = kit.h('span', { class: 'ship-detail' })
        parts.set(el, { line, steps, detail })
        el.shadowRoot.replaceChildren(kit.h('span', { class: 'ship' }, line, detail))
      }
      const { line, steps, detail } = parts.get(el)
      const shown = progress(el.value)
      const lang = el.context?.locale
      const compact = el.context?.placement === 'index' || el.context?.placement === 'related'
      const refunded = shown?.stage === 'refunded'
      // A refund keeps the steps it reached (paid, at least) and ends the line in red.
      const reached = shown ? (refunded ? 1 : STEPS.indexOf(shown.stage)) : -1
      line.dataset.compact = String(compact)
      line.dataset.refunded = String(refunded)
      steps.forEach((step, index) => {
        step.dataset.reached = String(index <= reached)
        step.querySelector('.ship-label').textContent = compact ? '' : say(STEPS[index], {}, lang)
      })
      const stage = shown ? say(shown.stage, {}, lang) : emptyOf(el.schema)
      line.setAttribute('aria-label', say('shipment_at', { stage }, lang))
      detail.hidden = compact || !shown?.tracking
      detail.textContent = shown?.tracking ? say('tracking', { number: shown.tracking }, lang) : ''
    },
  })
}
