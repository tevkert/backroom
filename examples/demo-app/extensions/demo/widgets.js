// The demo's widget element, on backroom's extension kit: the orders by status as one stacked
// strip, each status a link to the orders it counts.
import { defineElement, h, paths } from '/vendor/backroom/kit/v1/kit.js'
import { count, say } from './words.js'

/** `order_status_strip`'s categories, in its order (the labels are translated, the keys aren't). */
const STATUSES = ['pending', 'paid', 'shipped', 'refunded']

defineElement('demo-status-strip', {
  seam: 'widget',
  render(el, { first }) {
    if (first) el.shadowRoot.replaceChildren(h('div', { class: 'status-strip' }, h('div', { class: 'strip', role: 'img' }), h('ul', { class: 'legend' }), h('p', { class: 'muted note', role: 'status' })))
    const strip = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.strip'))
    const legend = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.legend'))
    const note = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.note'))
    // A chart's categories and its one series (`ChartData::bars`).
    const chart = el.data?.kind === 'chart' ? el.data : null
    const labels = chart?.categories ?? []
    const values = (chart?.series[0]?.values ?? []).map((value) => Number(value) || 0)
    const total = values.reduce((sum, value) => sum + value, 0)
    strip.setAttribute('aria-label', labels.map((label, index) => `${label}: ${count(values[index])}`).join(', '))
    strip.replaceChildren(
      ...values.map((value, index) => {
        const segment = h('span', { class: 'segment', 'data-status': STATUSES[index] ?? '' })
        segment.style.flexGrow = String(value)
        return segment
      }),
    )
    legend.replaceChildren(
      ...labels.map((label, index) =>
        h(
          'li',
          null,
          h(
            'button',
            { type: 'button', class: 'link', 'data-status': STATUSES[index] ?? '', onclick: () => open(el, STATUSES[index]) },
            h('span', { class: 'dot', 'aria-hidden': 'true' }),
            `${label} `,
            h('strong', null, count(values[index])),
          ),
        ),
      ),
    )
    note.toggleAttribute('data-shown', Boolean(el.error))
    note.textContent = el.error ? say('not_refreshed', { message: el.error.message }) : el.loading ? say('refreshing') : say('orders', { count: count(total) })
  },
})

/** The orders list, filtered to `status`. */
function open(el, status) {
  if (status) el.host.navigate(paths.spa.list('orders', `?filter[status][eq]=${status}`))
}
