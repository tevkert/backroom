// Tests `{{tag}}` in a jsdom window: `node --test "extensions/_tests/*.test.mjs"` (Node 22.15 or later, and
// `npm i -D jsdom`). `backroom:extension` wrote it once and never rewrites it: it is yours.
import assert from 'node:assert/strict'
import { after, test } from 'node:test'
import { JSDOM } from 'jsdom'
import { fakeForm, mountForm, scenario, settle, setupDom } from '../_kit/testing.js'

// The window first: the element module defines its tag when it loads.
const dom = setupDom(JSDOM)
after(() => dom.cleanup())
await import('../{{id}}/{{tag}}.js')

// One member of each kind the starter draws. Replace them with your binding's members.
const form = () =>
  fakeForm(
    {
      name: { label: 'Name', value: 'Ada', schema: { type: 'string' } },
      supplier_id: { label: 'Supplier', value: 7, choiceLabel: 'Acme', schema: { type: ['integer', 'string', 'null'], 'x-admin': { relation: { resource: 'suppliers' } } } },
      warehouse: { label: 'Warehouse', schema: { type: ['string', 'null'], 'x-admin': { options: 'dynamic' } } },
      priority: {
        label: 'Priority',
        value: 2,
        schema: { type: ['integer', 'null'], enum: [1, 2, 3, null], oneOf: [{ const: 1, title: 'Low' }, { const: 2, title: 'Normal' }, { const: 3, title: 'High' }, { type: 'null' }] },
      },
      slot: { label: 'Slot', value: '09:00', schema: { type: 'string', enum: ['09:00', '13:00'], 'x-admin': { kind: 'time' } } },
      'gift wrap': { label: 'Gift wrap', value: null, schema: { type: ['boolean', 'null'] } },
    },
    { options: async (name, text) => ({ ok: true, choices: name === 'supplier_id' ? [{ value: { digits: '9007199254740993' }, label: `Big ${text}` }] : [{ value: 'north', label: 'North' }] }) },
  )

const mount = (given) => mountForm('{{tag}}', { form: given, context: { binding: {{binding}} } })
const control = (el, name) => el.shadowRoot.querySelector(`[data-field="${name}"]`)
const type = async (input, text) => {
  input.value = text
  input.dispatchEvent(new window.Event('input'))
  await settle()
}
// A member's label names its control alone, and its control is described by its own error.
const wired = (el, name, label) => {
  const input = control(el, name)
  const root = el.shadowRoot
  assert.doesNotMatch(input.id, /\s/, `${name}: one id`)
  const labels = [...root.querySelectorAll('label')].filter((one) => one.control === input)
  assert.deepEqual(labels.map((one) => one.textContent), [label], `${name}: its label`)
  const error = root.getElementById(input.getAttribute('aria-describedby'))
  assert.ok(error?.classList.contains('error') && error.parentElement === input.parentElement, `${name}: described by its own error`)
}
const choose = async (select, value) => {
  select.value = value
  select.dispatchEvent(new window.Event('change'))
  await settle()
}

test('{{tag}} edits each kind of member and is ready', async () => {
  const fake = form()
  const { el, unmount } = await mount(fake)
  assert.equal(fake.readied, true)
  assert.equal(control(el, 'name').value, 'Ada')
  await type(control(el, 'name'), 'Grace')
  assert.equal(fake.fields.name.value, 'Grace')

  // Each member: a label naming its control alone, with the choices and the error beside them.
  for (const [name, entry] of Object.entries(fake.fields)) wired(el, name, entry.label)
  assert.equal(el.shadowRoot.querySelector('label [role="listbox"], label button, label .error, label input, label select'), null)

  // An enum's options are its titles and map back to its values (`null` isn't one); the empty one clears it.
  const priority = control(el, 'priority')
  assert.deepEqual([...priority.options].map((option) => option.textContent), ['—', 'Low', 'Normal', 'High'])
  assert.equal(priority.value, '1')
  await choose(priority, '2')
  assert.equal(fake.fields.priority.value, 3)
  await choose(priority, '')
  assert.equal(fake.calls.at(-1).value, undefined)
  assert.equal(fake.calls.at(-1).result.ok, true)

  // A belongs-to: its choices come from `options`, and a pick sets the choice's own value.
  const supplier = control(el, 'supplier_id')
  assert.equal(supplier.value, 'Acme')
  await type(supplier, 'big')
  el.shadowRoot.querySelector('[role="listbox"] button').click()
  await settle()
  const picked = fake.calls.findLast((call) => call.method === 'set' && call.name === 'supplier_id')
  assert.deepEqual(picked.value, { digits: '9007199254740993' })
  assert.equal(picked.result.ok, true)

  // Declared choices win over the kind: a time with an enum is a select.
  assert.equal(control(el, 'slot').tagName, 'SELECT')

  // A nullable boolean: yes, no or none.
  await choose(control(el, 'gift wrap'), 'true')
  assert.equal(fake.fields['gift wrap'].value, true)

  assert.equal(el.focusField('priority', []), true)
  assert.equal(el.focusField('nothing', []), false)
  unmount()

  // Ids stay apart where names nearly meet: `note`'s error and `note-error`'s control.
  const pair = await mount(fakeForm({
    note: { label: 'Note', value: '', schema: { type: 'string' } },
    'note-error': { label: 'Note error', value: '', schema: { type: 'string' } },
  }))
  wired(pair.el, 'note', 'Note')
  wired(pair.el, 'note-error', 'Note error')
  pair.unmount()
})

test('{{tag}} with a member the viewer may not write', async () => {
  const fake = scenario(form(), 'restricted', ['name'])
  const { el, unmount } = await mount(fake)
  assert.equal(control(el, 'name').disabled, true)
  await type(control(el, 'name'), 'Grace')
  assert.equal(fake.calls.at(-1).result.code, 'not_writable')
  assert.equal(fake.fields.name.value, 'Ada')
  unmount()
})

test('{{tag}} before it is the editor', async () => {
  const fake = form()
  const { el, update, unmount } = await mount(scenario(fake, 'pending'))
  await type(control(el, 'name'), 'Grace')
  assert.equal(fake.calls.at(-1).result.code, 'busy')
  assert.equal(fake.fields.name.value, 'Ada')
  // Backroom hands the element the live form once it is the editor.
  await update(fake)
  assert.equal(control(el, 'name').disabled, false)
  unmount()
})

test('{{tag}} without a member', async () => {
  const { el, update, unmount } = await mount(scenario(form(), 'missing', ['gift wrap']))
  assert.equal(control(el, 'gift wrap'), null)
  assert.equal(control(el, 'name').value, 'Ada')

  // A member appears, then another goes away, while one is being typed in: it keeps its focus,
  // selection and text.
  const name = control(el, 'name')
  name.focus()
  await type(name, 'Grace')
  name.setSelectionRange(1, 3)
  const kept = () => {
    assert.ok(el.shadowRoot.activeElement === name, 'still focused')
    assert.ok(control(el, 'name') === name, 'the same control')
    assert.deepEqual([name.value, name.selectionStart, name.selectionEnd], ['Grace', 1, 3])
  }
  await update(form())
  assert.notEqual(control(el, 'gift wrap'), null)
  kept()
  await update(scenario(form(), 'missing', ['slot']))
  assert.equal(control(el, 'slot'), null)
  kept()
  // In the form's order.
  assert.deepEqual([...el.shadowRoot.querySelectorAll('[data-field]')].map((one) => one.dataset.field), ['name', 'supplier_id', 'warehouse', 'priority', 'gift wrap'])
  unmount()
})

test('{{tag}} after its form was replaced', async () => {
  const fake = form()
  const { el, update, unmount } = await mount(fake)
  await update(scenario(fake, 'stale'))
  await type(control(el, 'name'), 'Grace')
  assert.equal(fake.calls.at(-1).result.code, 'stale')
  assert.equal(fake.fields.name.value, 'Ada')
  unmount()
})
