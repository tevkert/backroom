// A display element on the kit: one field's value, read-only, typed by the kit's declarations.
import { defineDisplay, h } from '/vendor/backroom/kit/v1/kit.js'

defineDisplay('consumer-display', {
  props: ['compact'],
  styles: '.dot { display: inline-block }',
  render(el) {
    /** @type {string} */
    const where = el.context.placement
    const text = el.label ?? (el.value === null ? (el.schema['x-admin']?.hints ? '—' : '') : JSON.stringify(el.value))
    const sheets = el.host.adoptedStyleSheets.length
    el.shadowRoot.replaceChildren(h('span', { class: 'dot', title: `${where} ${el.context.resource}/${el.context.recordId ?? 'new'} ${sheets}` }, text))
    void el.compact
  },
})
