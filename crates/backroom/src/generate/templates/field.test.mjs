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

test('{{tag}} shows the value and sends what is typed', async () => {
  const mounted = await mount('{{tag}}', { seam: 'field', props: { value: 'before', schema: { type: 'string', title: 'Name' } } })
  const input = mounted.el.shadowRoot.querySelector('input')
  assert.equal(input.value, 'before')
  assert.equal(input.getAttribute('aria-label'), 'Name')
  input.value = 'after'
  input.dispatchEvent(new Event('input'))
  assert.deepEqual(mounted.events('backroom-change').map((event) => event.detail), [{ value: 'after' }])
  await mounted.set({ readOnly: true })
  assert.equal(input.hidden, true, 'the record page shows the value instead')
  mounted.unmount()
})
