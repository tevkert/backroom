// A shell element on the kit, with a nested element of no seam.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {{ count: number }} BadgeProps */

defineElement(/** @type {'consumer-badge'} */ ('consumer-badge'), /** @type {import('../../test-dist/kit/v1/kit.js').ElementSpec<undefined, BadgeProps>} */ ({
  props: ['count'],
  render(el) {
    el.shadowRoot.replaceChildren(h('span', null, el.count))
  },
}))

defineElement('consumer-shell', {
  seam: 'shell',
  render(el) {
    const slot = el.host.headerSlot?.() ?? null
    el.shadowRoot.replaceChildren(h('p', null, `${el.actor.name} on ${el.route.view} (${el.context.navStyle})`))
    if (slot && el.host.landmark) void el.host.landmark('nav:dashboard', slot)
  },
})
