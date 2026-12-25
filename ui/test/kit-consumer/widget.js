// A widget element on the kit: switches on its data's kind.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('consumer-widget', {
  seam: 'widget',
  render(el) {
    const data = el.data
    const text = data.kind === 'value' ? String(data.value) : data.kind === 'key_value' ? data.entries.map((entry) => entry.label).join(', ') : data.kind
    el.shadowRoot.replaceChildren(h('p', { class: el.loading ? 'stale' : null }, text, el.error ? ` (${el.error.message})` : null))
  },
})
