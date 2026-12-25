// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { mount, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

test('{{tag}} follows the route', async () => {
  const mounted = await mount('{{tag}}', { seam: 'shell', props: { actor: { id: 'user:1', name: 'Ada', kind: 'human', roles: [], impersonating: false }, route: { path: '/', query: '', view: 'dashboard', resource: null, recordId: null, pageId: null } } })
  assert.match(mounted.el.shadowRoot.textContent, /Ada, on dashboard/)
  await mounted.set({ route: { path: '/resources/orders', query: '', view: 'list', resource: 'orders', recordId: null, pageId: null } })
  assert.match(mounted.el.shadowRoot.textContent, /on list/)
  mounted.unmount()
})
