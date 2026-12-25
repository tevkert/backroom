// `{{tag}}`: a display element on the backroom extension kit, drawing one field's value read-only in
// list cells, related cells, the record page, the peek sheet and form asides. `backroom:extension`
// wrote it once and never rewrites it: it is yours. The kit is described in backroom's
// docs/extensions.md. A display element holds no links or controls and sends backroom no events:
// the table, the field link and the copy button around it are backroom's.
import { defineDisplay, h } from '/vendor/backroom/kit/v1/kit.js'

/**
 * One entry of an object: a nested object or list as JSON, anything else as text.
 * @param {unknown} item
 */
const brief = (item) => (item !== null && typeof item === 'object' ? JSON.stringify(item) : String(item))

/**
 * A short text for any value: an object's first few entries, a list's length.
 * @param {unknown} value
 */
const summary = (value) =>
  Array.isArray(value) ? `${value.length} items`
  : value && typeof value === 'object' ? Object.entries(value).slice(0, 3).map(([key, item]) => `${key}: ${brief(item)}`).join(', ')
  : String(value)

defineDisplay('{{tag}}', {
  styles: `
    .value { font-variant-numeric: tabular-nums; }
    .empty { opacity: 0.6; }
  `,
  render(el) {
    // `label` is an enum's or a choice's label; `context.placement` says where it is drawn.
    const { value, label, schema } = el
    const empty = value === null || value === undefined
    // The field's own word for nothing (`.empty_label(..)`), else a dash.
    const hints = /** @type {undefined | { empty_label?: string }} */ (schema?.['x-admin']?.hints)
    const text = empty ? (hints?.empty_label ?? '—') : (label ?? summary(value))
    el.shadowRoot.replaceChildren(h('span', { class: empty ? 'empty' : 'value' }, text))
  },
})
