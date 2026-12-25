// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakePage, mountScreen, scenario, settle, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

// Rows with the screen's fields and moves. Replace them with your resource's.
const page = () =>
  fakePage([
    {
      id: 1,
      // `tags` is a many-valued relation: its keys, titled where the page carries a title.
      values: { title: 'First', status: 'draft', tags: [1, 2, 3] },
      labels: { tags: { 1: 'Sale', 2: 'New' } },
      moves: [
        { action: 'publish', label: 'Publish' },
        { action: 'archive', label: 'Archive', result: { kind: 'failed', code: 'failed', message: 'The archive is down.' } },
      ],
    },
    { id: 2, values: { title: 'Second', status: 'draft', tags: [] }, moves: [{ action: 'publish', label: 'Publish', result: { kind: 'refused', code: 'stale' } }] },
  ])

const mount = (given) => mountScreen('{{tag}}', { mode: 'index', page: given })
const buttons = (el, label) => [...el.shadowRoot.querySelectorAll('button')].filter((button) => button.textContent === label)
const status = (el) => el.shadowRoot.querySelector('[role="status"]').textContent
const click = async (button) => {
  button.click()
  await settle()
}

test('{{tag}} draws the page and says what a move did', async () => {
  const mounted = await mount(page())
  const { el } = mounted
  assert.equal(mounted.readied, true)
  assert.match(el.shadowRoot.textContent, /First/)
  assert.match(el.shadowRoot.textContent, /2 on this page/)
  // Each key of a many-valued relation by its title, or as itself without one.
  const tags = [...el.shadowRoot.querySelectorAll('dd')].filter((dd) => dd.previousElementSibling?.textContent === 'tags')
  assert.deepEqual(tags.map((dd) => dd.textContent), ['Sale, New, 3', '—'])
  await click(buttons(el, 'Publish')[0])
  assert.equal(status(el), 'Done.')
  await click(buttons(el, 'Archive')[0])
  assert.equal(status(el), 'The archive is down.')
  await click(buttons(el, 'Publish')[1])
  assert.equal(status(el), 'Not run (stale).')
  // Backroom reads the page again after a completed move.
  assert.equal(mounted.refreshes, 0)
  mounted.unmount()
})

test('{{tag}} for a viewer who reads less and may not archive', async () => {
  const { el, unmount } = await mount(scenario(page(), 'restricted', ['status', 'archive']))
  assert.doesNotMatch(el.shadowRoot.textContent, /draft/)
  assert.equal(buttons(el, 'Archive').length, 0)
  assert.equal(buttons(el, 'Publish').length, 2)
  unmount()
})

test('{{tag}} while the first page loads', async () => {
  const { el, unmount } = await mount(scenario(page(), 'pending'))
  assert.match(el.shadowRoot.textContent, /Loading/)
  unmount()
})

test('{{tag}} without a value', async () => {
  const { el, unmount } = await mount(scenario(page(), 'missing', ['status']))
  assert.doesNotMatch(el.shadowRoot.textContent, /draft/)
  assert.match(el.shadowRoot.textContent, /First/)
  unmount()
})

test('{{tag}} after the page moved on', async () => {
  const fake = page()
  const { el, update, unmount } = await mount(fake)
  const kept = fake.rows[0].moves[0]
  await update(scenario(fake, 'stale'))
  assert.match(el.shadowRoot.textContent, /Updating/)
  assert.equal(buttons(el, 'Publish')[0].disabled, true)
  assert.deepEqual(await kept.run(), { kind: 'refused', code: 'stale' })
  unmount()
})
