// `{{tag}}`: a shell element on the backroom extension kit, mounted on every signed-in screen.
// `backroom:extension` wrote it once and never rewrites it: it is yours. The kit is described in
// backroom's docs/extensions.md.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

defineElement('{{tag}}', {
  seam: 'shell',
  styles: `
    :host { position: fixed; inset: auto 1rem 1rem auto; }
    aside { padding: 0.5rem 0.75rem; border-radius: 0.5rem; background: #fff; box-shadow: 0 2px 8px rgb(0 0 0 / 0.15); }
    h3 { margin: 0; font-size: 0.875rem; }
  `,
  render(el) {
    // `route` changes after each navigation; `host.headerSlot` and `host.landmark`, when present,
    // place it in the header or point at parts of the page.
    el.shadowRoot.replaceChildren(h('aside', null, h('h3', null, '{{class}}'), h('p', null, `${el.actor.name}, on ${el.route.view}`)))
  },
})
