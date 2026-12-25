// A field element on the kit, as an author writes it: typed by the kit's declarations.
import { defineElement, emitChange, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('consumer-field', {
  seam: 'field',
  styles: 'input { width: 100% }',
  render(el, update) {
    if (!update.first) return
    const input = h('input', { value: String(el.value ?? ''), disabled: el.disabled || el.readOnly, oninput: (/** @type {Event} */ event) => emitChange(el, /** @type {HTMLInputElement} */ (event.target).value) })
    el.shadowRoot.replaceChildren(h('label', null, el.schema.title ?? el.context.field, input))
    const host = el.host
    if ('upload' in host) {
      // A file field's host: `upload` is always there, so it is called without a check.
      const pick = h('input', { type: 'file', onchange: async () => { const file = pick.files?.[0]; if (file) emitChange(el, { upload: (await host.upload(file)).upload }) } })
      el.shadowRoot.append(pick)
    }
  },
})
