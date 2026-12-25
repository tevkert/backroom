// `guide-inbox` (admins on `main`, through `shell_element_for`), on backroom's extension kit: a small
// panel listing what this tab was showing that has gone, from `backroom-revoked`. A record that
// answers 404 arrives as an event ("order 42 was removed"), with a peek link in case it's back. A
// configuration change, such as a manifest that drops a dashboard item, mounts the inbox afresh,
// empty.
import { defineElement, h } from '/vendor/backroom/kit/v1/kit.js'

/** What each inbox has listed, newest first. */
const gone = new WeakMap()

defineElement('guide-inbox', {
  seam: 'shell',
  connected(el, signal) {
    el.addEventListener(
      'backroom-revoked',
      (event) => {
        const identities = /** @type {CustomEvent<{ identities: string[] }>} */ (event).detail.identities
        gone.set(el, [...identities.map(entry), ...(gone.get(el) ?? [])].slice(0, 5))
        paint(el)
      },
      { signal },
    )
  },
  render(el, { first }) {
    if (first) el.shadowRoot.replaceChildren(h('section', { class: 'inbox', 'aria-live': 'polite', 'aria-label': 'Gone' }, h('p', { class: 'muted' }), h('ul')))
    paint(el)
  },
})

function paint(el) {
  const items = gone.get(el) ?? []
  const panel = /** @type {HTMLElement} */ (el.shadowRoot.querySelector('.inbox'))
  const heading = /** @type {HTMLElement} */ (panel.querySelector('p'))
  const list = /** @type {HTMLElement} */ (panel.querySelector('ul'))
  panel.hidden = items.length === 0
  heading.textContent = el.actor.impersonating ? `Gone (viewing as ${el.actor.name})` : 'Gone'
  list.replaceChildren(
    ...items.map((item) =>
      h('li', null, item.text, item.record ? h('button', { type: 'button', class: 'link', onclick: () => peek(el, item.record) }, 'Look again') : null),
    ),
  )
}

/** The record's sheet, if it's readable after all; a refusal is a toast. */
function peek(el, { resource, id }) {
  el.host.openRecordModal({ mode: 'peek', resource, id }).catch((error) => el.host.toast({ message: error.message, tone: 'warning' }))
}

/**
 * A public identity (`record:`, `run:`, `item:`) in words; any other prefix is opaque.
 * @param {string} identity
 * @returns {{ text: string, record?: { resource: string, id: string } }}
 */
function entry(identity) {
  const [kind, ...rest] = identity.split(':')
  if (kind === 'record') {
    const [resource, ...id] = rest
    return { text: `${resource} ${id.join(':')} was removed. `, record: { resource, id: id.join(':') } }
  }
  if (kind === 'run') return { text: `Run ${rest.join(':')} is gone.` }
  if (kind === 'item') return { text: `Widget ${rest.join(':')} is gone.` }
  return { text: 'Something you were looking at is gone.' }
}
