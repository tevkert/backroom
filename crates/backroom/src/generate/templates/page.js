// `{{tag}}`: a page element on the backroom extension kit. `backroom:extension` wrote it once
// and never rewrites it: it is yours. The kit is described in backroom's docs/extensions.md.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('{{tag}}', {
  seam: 'page',
  styles: `
    h2 { margin: 0 0 1rem; }
    ul { list-style: none; padding: 0; display: grid; gap: 0.5rem; }
  `,
  render(el) {
    // `items` holds each board item's live feed; `sections` the record sections; `actions` what
    // `host.runAction` may run.
    const feeds = Object.values(el.items).map((feed) =>
      h('li', null, h('strong', null, feed.item.title), ' ', feed.loading ? '…' : feed.error ? feed.error.message : feed.data ? feed.data.kind : '—', h('button', { type: 'button', onclick: () => feed.refresh() }, 'Refresh')),
    )
    const actions = el.actions.map((action) =>
      h('button', { type: 'button', onclick: () => void el.host.runAction({ resource: action.resource, action: action.action }) }, action.label),
    )
    el.shadowRoot.replaceChildren(h('h2', null, el.page.title), h('ul', null, feeds), ...actions)
  },
})
