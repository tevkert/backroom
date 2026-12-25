// The glue's other modes, through the fixtures `npm run build` writes to `.test-build/`: a form
// element (readiness, declining, the default focus) and an index screen.
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakeForm, fakePage, mountForm, mountScreen, setupDom } from '../_kit/testing.js'

let dom
before(async () => {
  dom = setupDom(JSDOM)
  await import(new URL('../.test-build/form-view.js', import.meta.url).href)
  await import(new URL('../.test-build/index-view.js', import.meta.url).href)
})
after(() => dom.cleanup())

async function until(check, what, ms = 2000) {
  const end = Date.now() + ms
  while (!check()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`)
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
}

const fields = () => fakeForm({ quantity: { value: 3, schema: { type: 'integer' } }, '1st': { value: 'a' }, 'say "hi"': { value: 'b' } })

test('7. a form view: ready after its first commit, declining on a render that throws, first or later', async () => {
  const mounted = await mountForm('recipe-form', { form: fields() })
  await until(() => mounted.form.readied, 'ready')
  assert.ok(mounted.el.shadowRoot.querySelector('input[data-field="quantity"]') !== null, 'drawn when ready')
  assert.equal(mounted.el.shadowRoot.querySelector('input[data-field="quantity"]').value, '3')
  assert.equal(mounted.form.declined, undefined)
  mounted.unmount()

  const broken = await mountForm('recipe-form-throws', { form: fakeForm({ boom: { value: 'x' } }) })
  await until(() => broken.form.declined !== undefined, 'decline')
  assert.match(broken.form.declined, /the view broke/)
  assert.equal(broken.form.readied, false)
  broken.unmount()

  const later = await mountForm('recipe-form-throws', { form: fakeForm({ fine: { value: 'x' } }) })
  await until(() => later.form.readied, 'ready')
  const next = fakeForm({ later: { value: 'x' } })
  await later.update(next)
  await until(() => next.declined !== undefined, 'decline after ready')
  assert.match(next.declined, /the view broke later/)
  later.unmount()
})

test('7. the default focus finds a control by its exact data-field or name, and says when focus landed', async () => {
  const mounted = await mountForm('recipe-form', { form: fields() })
  await until(() => mounted.form.readied, 'ready')
  const root = mounted.el.shadowRoot
  for (const [name, selector] of [['quantity', '[data-field="quantity"]'], ['1st', '[data-field="1st"]'], ['say "hi"', 'input[name]']]) {
    assert.equal(mounted.el.focusField(name, []), true, name)
    assert.ok(root.activeElement === root.querySelector(selector), `${name} has focus`)
  }
  const focused = root.activeElement
  assert.equal(mounted.el.focusField('nope', []), false)
  assert.equal(mounted.el.focusField('say', []), false, 'no partial match')
  assert.equal(mounted.el.focusField('locked', []), false, 'a disabled control takes no focus')
  assert.equal(mounted.el.focusField('label-only', []), false, 'nor does a span')
  assert.ok(root.activeElement === focused, 'focus unchanged')
  mounted.unmount()
})

test('7. an index view draws the page\'s rows', async () => {
  const mounted = await mountScreen('recipe-board', { mode: 'index', page: fakePage([{ id: 1, values: { title: 'A' } }, { id: 2, values: { title: 'B' } }]) })
  await until(() => mounted.readied, 'ready')
  assert.deepEqual([...mounted.el.shadowRoot.querySelectorAll('li')].map((li) => [li.dataset.id, li.textContent]), [['1', 'A'], ['2', 'B']])
  await mounted.update(fakePage([{ id: 3, values: { title: 'C' } }]))
  await until(() => mounted.el.shadowRoot.querySelectorAll('li').length === 1, 'the new page')
  assert.equal(mounted.el.shadowRoot.querySelector('li').textContent, 'C')
  mounted.unmount()
})
