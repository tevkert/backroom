// A page element on the kit: its feeds and actions.
import { defineElement, h, paths } from '/vendor/backroom/kit/v1/kit.js'

defineElement('consumer-page', {
  seam: 'page',
  render(el, update) {
    const cards = Object.values(el.items).map((feed) => h('section', null, feed.item.title, h('button', { onclick: () => feed.refresh() }, 'Refresh')))
    const runs = el.actions.map((action) => h('button', { onclick: () => void el.host.runAction({ resource: action.resource, action: action.action }) }, action.label))
    const open = h('a', { href: '#', onclick: () => el.host.navigate(paths.spa.list('orders')) }, 'Orders')
    el.shadowRoot.replaceChildren(...cards, ...runs, open)
    el.addEventListener('keydown', () => el.tabs.select(el.tabs.items[0]?.id ?? ''), { signal: update.signal })
  },
})
