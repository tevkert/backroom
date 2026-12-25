// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { mountDisplay, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

test('{{tag}} shows its label, a nested value as text, then the empty mark or the field\'s word for nothing', async () => {
  const mounted = await mountDisplay('{{tag}}', { props: { value: 'shipped', label: 'Shipped', schema: { type: 'string' } } })
  assert.match(mounted.el.shadowRoot.textContent, /Shipped/)
  await mounted.set({ value: { stage: 'paid', at: { day: 1 } }, label: null })
  assert.equal(mounted.el.shadowRoot.querySelector('.value')?.textContent, 'stage: paid, at: {"day":1}')
  await mounted.set({ value: null, label: null })
  assert.match(mounted.el.shadowRoot.textContent, /—/)
  await mounted.set({ schema: { type: 'string', 'x-admin': { hints: { empty_label: 'Not yet' } } } })
  assert.equal(mounted.el.shadowRoot.querySelector('.empty')?.textContent, 'Not yet')
  mounted.unmount()
})

test('{{tag}} is no control: nothing focusable, and clicks and keys reach the table', async () => {
  const mounted = await mountDisplay('{{tag}}', { props: { value: { stage: 'paid' } } })
  const focusable = 'a[href], button, input, select, textarea, [tabindex]'
  assert.equal(mounted.el.shadowRoot.querySelector(focusable), null)
  assert.equal(mounted.el.hasAttribute('tabindex'), false)
  for (const event of [new window.MouseEvent('click', { bubbles: true, composed: true, cancelable: true }), new window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true, composed: true, cancelable: true })]) {
    let reached = false
    const listener = () => (reached = true)
    document.body.addEventListener(event.type, listener)
    const target = mounted.el.shadowRoot.firstElementChild ?? mounted.el
    target.dispatchEvent(event)
    document.body.removeEventListener(event.type, listener)
    assert.ok(reached, `${event.type} reached the page`)
    assert.equal(event.defaultPrevented, false, `${event.type} kept its default`)
  }
  mounted.unmount()
})
