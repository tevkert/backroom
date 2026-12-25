// Screens on the kit: a typed board (row values and action names), so a misspelled value, action or
// move call fails to compile, and a detail screen that opens a file through its snapshot.
import { defineScreen, h } from '/vendor/backroom/kit/v1/kit.js'

/** @typedef {{ title: string, status: 'draft' | 'in_review' | 'published' }} Article */

/** @type {import('../../test-dist/kit/v1/abi.js').ScreenSpec<'index', { compact: boolean }, Article, 'publish'>} */
const board = {
  mode: 'index',
  props: ['compact'],
  render(el) {
    const { page, refresh, host } = el
    /** @type {'loading' | 'ready' | 'stale' | 'error'} */
    const state = page.state
    /** @type {readonly ('title' | 'status')[]} */
    const fields = page.fields
    const cards = page.rows.map((row) => {
      /** @type {string | undefined} */
      const title = row.values.title
      /** @type {Readonly<Record<string, string>> | undefined} */
      const authors = row.labels.status
      return h('li', { 'data-id': row.id }, title ?? '', String(authors ?? ''),
        ...row.moves.map((move) => {
          /** @type {'publish'} */
          const action = move.action
          return h('button', {
            disabled: move.refusal !== null || state !== 'ready',
            title: move.refusal ?? '',
            onclick: async () => {
              const result = await move.run()
              if (result.kind === 'refused') {
                /** @type {'stale' | 'unavailable' | 'read_only' | 'busy'} */
                const code = result.code
                host.toast({ message: `Not moved (${code})` })
              } else if (result.kind === 'failed') host.toast({ message: result.message, tone: 'critical' })
              else if (result.kind === 'done') host.toast({ message: result.outcome.status })
              refresh()
            },
          }, action, move.label)
        }))
    })
    /** @type {string} */
    const resource = el.context.resource
    /** @type {'index' | 'detail'} */
    const mode = el.context.mode
    /** @type {boolean} */
    const readOnly = el.context.readOnly
    el.shadowRoot.replaceChildren(h('p', null, `${page.count} ${page.page} ${page.hasMore} ${fields.length} ${resource} ${mode} ${readOnly} ${el.compact}`), h('ul', null, cards))
    if (page.error) el.decline(page.error.message)
  },
}
defineScreen('consumer-board', board)

/** @typedef {{ name: string, contract: { readonly name: string } | null }} Supplier */

/** @type {import('../../test-dist/kit/v1/abi.js').ScreenSpec<'detail', {}, Supplier, 'rotate_key'>} */
const review = {
  mode: 'detail',
  ready: 'manual',
  render(el) {
    const { detail } = el
    const record = detail.record
    /** @type {string | null} */
    const url = detail.fileUrl('contract', { download: true })
    /** @type {number} */
    const pending = record?.pending ?? 0
    /** @type {string | null} */
    const recordId = el.context.recordId
    el.shadowRoot.replaceChildren(h('h2', null, record?.values.name ?? ''), url ? h('a', { href: url }, 'Contract') : '', String(pending), String(recordId))
    for (const action of record?.actions ?? []) {
      /** @type {'rotate_key'} */
      const name = action.action
      void name
    }
    if (detail.state === 'ready') el.ready()
  },
}
defineScreen('consumer-review', review)
