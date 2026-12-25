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

test('{{tag}} renders its data, then a refresh error', async () => {
  const mounted = await mount('{{tag}}', { seam: 'widget', props: { data: { kind: 'value', value: 42, format: { style: 'number' } }, shape: 'value', loading: false, error: null } })
  assert.match(mounted.el.shadowRoot.textContent, /42/)
  await mounted.set({ error: { message: 'The feed is down.' } })
  assert.match(mounted.el.shadowRoot.textContent, /The feed is down\./)
  mounted.unmount()
})
