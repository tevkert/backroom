// `{{tag}}`: a field element on the backroom extension kit. `backroom:extension` wrote it once
// and never rewrites it: it is yours. The kit is described in backroom's docs/extensions.md.
import { defineElement, emitChange, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('{{tag}}', {
  seam: 'field',
  styles: `
    input { font: inherit; padding: 0.375rem 0.5rem; width: 100%; box-sizing: border-box; }
    input[aria-invalid='true'] { outline: 2px solid #c0392b; }
  `,
  render(el, update) {
    if (update.first) {
      const input = h('input', { type: 'text', oninput: () => emitChange(el, input.value) })
      el.shadowRoot.replaceChildren(input, h('span', { class: 'value' }))
    }
    const input = /** @type {HTMLInputElement} */ (el.shadowRoot.querySelector('input'))
    const shown = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.value'))
    const text = el.value === null || el.value === undefined ? '' : String(el.value)
    // A form edits the value; the record page (`readOnly`) shows it.
    input.hidden = el.readOnly
    shown.hidden = !el.readOnly
    shown.textContent = text || '—'
    // Never under the cursor: the input keeps what the person is typing.
    if (el.shadowRoot.activeElement !== input) input.value = text
    input.disabled = el.disabled
    input.required = el.required
    input.setAttribute('aria-label', el.schema.title ?? el.context.field)
    input.setAttribute('aria-invalid', String(el.invalid))
  },
})
