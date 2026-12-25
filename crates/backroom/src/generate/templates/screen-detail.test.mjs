// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakeRecord, mountScreen, scenario, settle, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

// A record with a file and two actions. Replace them with your resource's.
const record = () =>
  fakeRecord(
    // `rooms` is a many-valued relation: its keys, titled where the record carries a title.
    { name: 'Lamp', price: '12.50', manual: { name: 'manual.pdf' }, rooms: [4, 5, 6] },
    {
      files: { manual: '/files/manual.pdf' },
      labels: { rooms: { 4: 'Study', 5: 'Hall' } },
      actions: [
        { action: 'restock', label: 'Restock' },
        { action: 'retire', label: 'Retire', result: { kind: 'done', outcome: { status: 'pending_approval' } } },
      ],
    },
  )

const mount = (given) => mountScreen('{{tag}}', { mode: 'detail', detail: given })
const button = (el, label) => [...el.shadowRoot.querySelectorAll('button')].find((node) => node.textContent === label)
const status = (el) => el.shadowRoot.querySelector('[role="status"]').textContent
const click = async (node) => {
  node.click()
  await settle()
}

test('{{tag}} draws the record, its file and what an action did', async () => {
  const mounted = await mount(record())
  const { el } = mounted
  assert.equal(mounted.readied, true)
  assert.match(el.shadowRoot.textContent, /Lamp/)
  assert.equal(el.shadowRoot.querySelector('a').getAttribute('href'), '/files/manual.pdf')
  // Each key of a many-valued relation by its title, or as itself without one.
  const rooms = [...el.shadowRoot.querySelectorAll('dd')].find((dd) => dd.previousElementSibling?.textContent === 'rooms')
  assert.equal(rooms?.textContent, 'Study, Hall, 6')
  await click(button(el, 'Restock'))
  assert.equal(status(el), 'Done.')
  await click(button(el, 'Retire'))
  assert.equal(status(el), 'Waiting for approval.')
  // Backroom reads the record again after a completed write.
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})

test('{{tag}} for a viewer who reads less and may not retire', async () => {
  const { el, unmount } = await mount(scenario(record(), 'restricted', ['price', 'retire']))
  assert.doesNotMatch(el.shadowRoot.textContent, /12\.50/)
  assert.equal(button(el, 'Retire'), undefined)
  unmount()
})

test('{{tag}} while the record loads, and when it could not be read', async () => {
  const { el, update, unmount } = await mount(scenario(record(), 'pending'))
  assert.match(el.shadowRoot.textContent, /Loading/)
  await update(fakeRecord(null, { state: 'error', error: { code: 'not_found', message: 'This record is gone.' } }))
  assert.match(el.shadowRoot.textContent, /This record is gone\./)
  unmount()
})

test('{{tag}} without a file', async () => {
  const { el, unmount } = await mount(scenario(record(), 'missing', ['manual']))
  assert.equal(el.shadowRoot.querySelector('a'), null)
  assert.match(el.shadowRoot.textContent, /Lamp/)
  unmount()
})

test('{{tag}} after the record was read again', async () => {
  const fake = record()
  const { el, update, unmount } = await mount(fake)
  await update(scenario(fake, 'stale'))
  await click(button(el, 'Restock'))
  assert.equal(status(el), 'Not run (stale).')
  unmount()
})
