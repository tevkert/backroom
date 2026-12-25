// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakeHost, mount, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

test('{{tag}} lists its feeds and runs an action through the host', async () => {
  let refreshed = 0
  const host = fakeHost()
  const feed = { item: { id: 'orders', kind: 'widget', title: 'Open orders' }, data: null, loading: false, error: null, refresh: () => refreshed++ }
  const mounted = await mount('{{tag}}', {
    seam: 'page',
    host,
    props: { page: { id: 'board', title: 'Board' }, items: { orders: feed }, actions: [{ resource: 'orders', action: 'ship', label: 'Ship' }] },
  })
  assert.match(mounted.el.shadowRoot.textContent, /Open orders/)
  const buttons = [...mounted.el.shadowRoot.querySelectorAll('button')]
  buttons.find((button) => button.textContent === 'Refresh')?.click()
  buttons.find((button) => button.textContent === 'Ship')?.click()
  assert.equal(refreshed, 1)
  assert.deepEqual(host.actions, [{ resource: 'orders', action: 'ship' }])
  mounted.unmount()
})
