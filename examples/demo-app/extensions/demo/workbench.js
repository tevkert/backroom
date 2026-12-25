// The order workbench, on backroom's extension kit: the page's body, built from its feeds. It shows
// the status strip (the widget element again), the shop's settings with a maintenance switch, the
// page's actions as buttons, and a few host calls: a pending count (`host.api`), a peek at the
// newest order and a note on it (`openRecordModal`).
import './widgets.js'
import { defineElement, h, paths } from '/vendor/backroom/kit/v1/kit.js'
import { count } from './words.js'

/** A host call's refusal, as a toast. */
const refused = (el, error) => el.host.toast({ message: error?.message ?? String(error), tone: 'warning' })

const benches = new WeakMap()

defineElement('demo-workbench', {
  seam: 'page',
  render(el, { first }) {
    if (first) build(el)
    const { strip, settings, buttons } = benches.get(el)
    // The status strip is the page's one board item; it gets the same properties a widget does.
    const feed = el.items['order-status-strip']
    Object.assign(strip, { host: el.host, context: el.context, data: feed?.data ?? null, loading: Boolean(feed?.stale), error: feed?.error ?? null })

    const [id, section] = Object.entries(el.sections)[0] ?? []
    const shop = section?.data
    // `replaceChildren` would write a `null` as the text "null".
    const children = section?.revoked
      ? [h('p', { class: 'muted' }, 'The settings are no longer available.')]
      : shop
        ? [
            h('p', null, h('strong', null, String(shop.shop_name ?? '—')), ` · ${shop.currency ?? ''}`),
            h('p', null, `Checkout is ${shop.maintenance ? 'closed (maintenance)' : 'open'}.`),
            section.notice ? h('p', { class: 'muted', role: 'status' }, section.notice) : null,
            section.editable
              ? h('button', { type: 'button', disabled: section.saving, onclick: () => maintenance(el, id, !shop.maintenance) }, shop.maintenance ? 'Open checkout' : 'Close checkout')
              : h('p', { class: 'muted' }, 'Read-only for you.'),
          ]
        : [h('p', { class: 'muted' }, 'Loading…')]
    settings.replaceChildren(...children.filter((child) => child !== null))
    buttons.replaceChildren(...el.actions.map((action) => h('button', { type: 'button', onclick: () => run(el, action) }, action.label)))
  },
})

function build(el) {
  const pending = h('strong', null, '…')
  // Its host before it connects: the strip styles its own shadow root from it.
  const strip = Object.assign(document.createElement('demo-status-strip'), { host: el.host, context: el.context })
  const parts = { pending, strip, settings: h('div', { class: 'settings' }), buttons: h('div', { class: 'buttons' }) }
  benches.set(el, parts)
  void countPending(el)
  el.shadowRoot.replaceChildren(
    h(
      'div',
      { class: 'workbench' },
      h(
        'section',
        { class: 'card' },
        h('h2', null, 'Orders'),
        h('p', null, 'Pending: ', pending),
        strip,
        h(
          'div',
          { class: 'buttons' },
          h('button', { type: 'button', onclick: () => peek(el) }, 'Peek at the newest order'),
          h('button', { type: 'button', onclick: () => note(el) }, 'Note on the newest order'),
          h('button', { type: 'button', class: 'link', onclick: () => el.host.navigate(paths.spa.list('orders')) }, 'All orders'),
        ),
      ),
      h('section', { class: 'card' }, h('h2', null, 'Shop'), parts.settings),
      h('section', { class: 'card' }, h('h2', null, 'Actions'), parts.buttons),
    ),
  )
}

/** The pending orders, counted by the orders API. */
async function countPending(el) {
  try {
    const response = await el.host.api(paths.api.collection('orders', 'count', '?filter[status][eq]=pending'))
    if (response.ok) benches.get(el).pending.textContent = count((await response.json()).total)
  } catch (error) {
    if (!(error instanceof Error && error.name === 'AbortError')) refused(el, error)
  }
}

/** The newest order's id (the orders list sorts newest first). */
async function newestOrder(el) {
  const response = await el.host.api(paths.api.list('orders', '?per_page=1'))
  const reply = response.ok ? await response.json() : null
  return reply?.data?.[0]?.id ?? null
}

async function peek(el) {
  try {
    const id = await newestOrder(el)
    if (id) await el.host.openRecordModal({ mode: 'peek', resource: 'orders', id: String(id) })
  } catch (error) {
    refused(el, error)
  }
}

async function note(el) {
  try {
    const id = await newestOrder(el)
    if (!id) return
    const created = await el.host.openRecordModal({ mode: 'create', resource: 'notes', defaults: { subject_type: 'order', subject_id: String(id) } })
    if (created) el.host.toast({ message: `Note “${created.label}” added.`, tone: 'positive' })
  } catch (error) {
    refused(el, error)
  }
}

async function maintenance(el, id, on) {
  const saved = await el.sections[id].save({ maintenance: on })
  if (saved) el.host.toast({ message: on ? 'Checkout is closed.' : 'Checkout is open.', tone: 'info' })
}

async function run(el, action) {
  try {
    const outcome = await el.host.runAction({ resource: action.resource, action: action.action })
    if (outcome) void countPending(el)
  } catch (error) {
    refused(el, error)
  }
}
