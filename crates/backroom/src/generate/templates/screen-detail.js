// `{{tag}}`: a detail screen on the backroom extension kit, the body of a record's Details tab
// (`o.screens(|s| { s.detail("{{tag}}"); })`). `backroom:extension` wrote it once and never
// rewrites it: it is yours. Screens are described in backroom's docs/extensions.md.
//
// A lazy entry module: backroom loads it when a record page needs `{{tag}}`. Don't import it from
// your extension's eager module (that is another URL, and would run it a second time).
import { defineScreen, h } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {import('/vendor/backroom/kit/v1/kit.js').ScreenSpec<'detail', {}>} Spec */
// After `backroom:extension --types <resource> --panel <id>`, replace the typedef above with:
// /** @typedef {import('../_types/<panel>/<resource>.js').DetailSpec} Spec */
/** @typedef {Parameters<Spec['render']>[0]} El */
/** @typedef {keyof NonNullable<El['detail']['record']>['values'] & string} Name */
/** @typedef {import('/vendor/backroom/kit/v1/kit.js').MoveResult} MoveResult */

/** Each element's outcome line, kept across renders. @type {WeakMap<HTMLElement, HTMLElement>} */
const outcomes = new WeakMap()

const STYLES = `
  :host { display: block; }
  dl { display: grid; grid-template-columns: minmax(8rem, auto) 1fr; gap: 0.5rem 1rem; margin: 0 0 1rem; font-size: 0.875rem; }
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

/** What an action did, in a line (`cancelled` says nothing). */
function said(/** @type {MoveResult} */ result) {
  if (result.kind === 'done') {
    const status = result.outcome.status
    return status === 'completed' ? 'Done.' : status === 'pending_approval' ? 'Waiting for approval.' : status === 'queued' ? 'Queued.' : `Done (${status}).`
  }
  if (result.kind === 'refused') return `Not run (${result.code}).`
  if (result.kind === 'failed') return result.message
  return ''
}

/** @type {Spec} */
const spec = {
  mode: 'detail',
  styles: STYLES,
  render(el) {
    const { record, state, error } = el.detail
    let outcome = outcomes.get(el)
    if (!outcome) {
      outcome = h('p', { class: 'line', role: 'status' })
      outcomes.set(el, outcome)
    }
    const line = outcome
    if (!record) {
      // The first read, or a read that failed.
      const why = state === 'loading' ? 'Loading…' : error?.message ?? 'The record could not be read.'
      el.shadowRoot.replaceChildren(h('p', { class: 'line', role: 'status' }, why))
      return
    }
    const names = /** @type {Name[]} */ (Object.keys(record.values))
    const rows = names.map((name) => {
      const value = record.values[name]
      // A file's URL comes from this snapshot only; it answers null for anything else.
      const url = el.detail.fileUrl(name)
      const titles = record.labels[name]
      return [h('dt', null, name), h('dd', null, url ? h('a', { href: url }, titles?.[text(value)] ?? 'Open') : shown(value, titles))]
    })
    const actions = record.actions.map((action) =>
      h('button', {
        type: 'button',
        disabled: action.refusal !== null,
        title: action.refusal,
        // The host reads the record again after a completed write: nothing to refresh here.
        onclick: async () => void (line.textContent = said(await action.run())),
      }, action.label))
    el.shadowRoot.replaceChildren(h('dl', null, rows), h('div', null, actions), line)
  },
}

defineScreen('{{tag}}', spec)
