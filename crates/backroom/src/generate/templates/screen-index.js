// `{{tag}}`: an index screen on the backroom extension kit, the body of a resource's list
// (`o.screens(|s| { s.index("{{tag}}", (..)); })`). `backroom:extension` wrote it once and never
// rewrites it: it is yours. Screens are described in backroom's docs/extensions.md.
//
// A lazy entry module: backroom loads it when the list needs `{{tag}}`. Don't import it from your
// extension's eager module (that is another URL, and would run it a second time).
import { defineScreen, h } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {import('/vendor/backroom/kit/v1/kit.js').ScreenSpec<'index', {}>} Spec */
// After `backroom:extension --types <resource> --panel <id>`, replace the typedef above with:
// /** @typedef {import('../_types/<panel>/<resource>.js').IndexSpec} Spec */
/** @typedef {Parameters<Spec['render']>[0]} El */
/** @typedef {import('/vendor/backroom/kit/v1/kit.js').MoveResult} MoveResult */

/** Each element's outcome line, kept across renders. @type {WeakMap<HTMLElement, HTMLElement>} */
const outcomes = new WeakMap()

const STYLES = `
  :host { display: block; }
  ul { display: grid; gap: 0.75rem; grid-template-columns: repeat(auto-fill, minmax(14rem, 1fr)); margin: 0; padding: 0; list-style: none; }
  li { border: 1px solid var(--border, #ddd); border-radius: 0.5rem; padding: 0.75rem; }
  dl { margin: 0 0 0.5rem; display: grid; grid-template-columns: auto 1fr; gap: 0.25rem 0.5rem; font-size: 0.875rem; }
  dt { color: var(--muted-foreground, #666); }
  dd { margin: 0; }
  .line { font-size: 0.875rem; color: var(--muted-foreground, #666); }
`

/** A value as text: an integer beyond 2^53 arrives as `{ digits }`. */
function text(/** @type {unknown} */ value) {
  if (value === null || value === undefined) return '—'
  if (typeof value === 'object' && typeof (/** @type {{ digits?: unknown }} */ (value).digits) === 'string') return /** @type {{ digits: string }} */ (value).digits
  return typeof value === 'object' ? JSON.stringify(value) : String(value)
}

/** A value as shown: a relation's key as its title when the snapshot carries one, and each key
 * of a many-valued relation the same way, else as text. */
function shown(/** @type {unknown} */ value, /** @type {Readonly<Record<string, string>> | undefined} */ titles) {
  if (Array.isArray(value)) return value.length === 0 ? '—' : value.map((key) => titles?.[text(key)] ?? text(key)).join(', ')
  return titles?.[text(value)] ?? text(value)
}

/** What a move did, in a line (`cancelled` says nothing). */
function said(/** @type {MoveResult} */ result) {
  if (result.kind === 'done') {
    const status = result.outcome.status
    return status === 'completed' ? 'Done.' : status === 'pending_approval' ? 'Waiting for approval.' : status === 'queued' ? 'Queued.' : `Done (${status}).`
  }
  if (result.kind === 'refused') return `Not run (${result.code}).`
  if (result.kind === 'failed') return result.message
  return ''
}

/** The page's state, in a line. */
function state(/** @type {El['page']} */ page) {
  if (page.state === 'loading') return 'Loading…'
  if (page.state === 'stale') return 'Updating…'
  if (page.state === 'error') return page.error?.message ?? 'The list could not be read.'
  return page.count === 0 ? 'Nothing on this page.' : `${page.count} on this page`
}

/** @type {Spec} */
const spec = {
  mode: 'index',
  styles: STYLES,
  render(el) {
    const page = el.page
    let outcome = outcomes.get(el)
    if (!outcome) {
      outcome = h('p', { class: 'line', role: 'status' })
      outcomes.set(el, outcome)
    }
    const line = outcome
    const cards = page.rows.map((row) =>
      h('li', null,
        h('dl', null, page.fields.map((name) => {
          // A relation's value shows as its title when the page carries one.
          return [h('dt', null, name), h('dd', null, shown(row.values[name], row.labels[name]))]
        })),
        row.moves.map((move) =>
          h('button', {
            type: 'button',
            disabled: move.refusal !== null || page.state !== 'ready',
            title: move.refusal,
            // The host reads the page again after a completed write: nothing to refresh here.
            onclick: async () => void (line.textContent = said(await move.run())),
          }, move.label)),
      ))
    el.shadowRoot.replaceChildren(h('p', { class: 'line' }, state(page)), h('ul', { role: 'list' }, cards), line)
  },
}

defineScreen('{{tag}}', spec)
