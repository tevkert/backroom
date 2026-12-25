// SPA tests: form elements, the extension elements that edit a panel's or a group's fields.
import { tabTo } from './fixtures.mjs'
import assert from 'node:assert/strict'
import { RECORD_ACTIONS, incidental, mount, page, record, shellRead, sleep, test } from './harness.mjs'
import { actionEntry, choose, field, group, m17Choose, m17FileHints, m29Uploads, m32Until, manifest, ruBootstrap, written } from './fixtures.mjs'

const TAG = 'ext-pricing'
const LAZY_URL = '/vendor/backroom/ext/main/ext/pricing.js?id=h2'
const panel = (name, extra = {}) => ({ name, tab: null, columns: 2, aside: false, collapsed: false, description: null, ...extra })
const EAGER = { extensions: [{ id: 'ext', elements: [TAG], stylesheets: [] }] }
const lazyBoot = (extra = {}) => ({ extensions: [{ id: 'ext', elements: [TAG], stylesheets: [], lazy: [{ url: LAZY_URL, elements: [TAG] }], ...extra }] })

/** The articles with a bound "Pricing" panel beside a plain "Basics" one. */
const pricingFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }, { panel: 'Basics' }),
  field('quantity', { type: ['integer', 'null'] }, { panel: 'Pricing' }),
  field('stock', { type: 'integer' }, { panel: 'Pricing' }),
  field('price', { type: 'string', format: 'decimal' }, { panel: 'Pricing', kind: 'decimal', required: true }),
  field('currency', { type: 'string', enum: ['EUR', 'USD'] }, { panel: 'Pricing' }),
]

function pricing({ fields = pricingFields(), panels = [panel('Basics'), panel('Pricing', { form_element: TAG })], actor } = {}) {
  const schema = manifest({ fields, actor })
  schema.resources[0].layout = { tabs: [], panels, wide: false }
  return schema
}

/**
 * Defines the form element `tag`: it keeps each `form` it is given (`el.forms`, `el.form` the last)
 * and calls `form.ready()` when connected unless `ready` is false. `hooks` may throw; `disconnect` runs
 * in `disconnectedCallback`.
 */
function defineForm(window, tag = TAG, { ready = true, construct, connect, disconnect, setForm, focus } = {}) {
  class FormElement extends window.HTMLElement {
    constructor() {
      super()
      this.forms = []
      construct?.(this)
    }
    get form() { return this.forms.at(-1) }
    set form(value) {
      setForm?.(this, value)
      this.forms.push(value)
    }
    connectedCallback() {
      connect?.(this)
      if (ready) this.form.ready()
    }
    disconnectedCallback() { disconnect?.(this) }
    focusField(name, path) { return focus ? focus(this, name, path) : false }
  }
  window.customElements.define(tag, FormElement)
}

/** A record page's API: the record, and `write(method, body)` for each write (default: saved as sent). */
const editApi = (row, write) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && path.startsWith('/resources/articles/records/')) return { body: { data: row, labels: {}, version: 'v1', actions: RECORD_ACTIONS } }
  if (method !== 'GET') return write?.(method, body, path) ?? { status: method === 'POST' ? 201 : 200, body: written({ ...row, ...body }) }
  return incidental(method, path)
}

const createApi = (write) => editApi({ id: 7 }, write)

/** Mounts `path` with the pricing schema and an eager, defined `ext-pricing`. */
const open = (path, { schema = pricing(), api, boot = EAGER, hooks, define = true, before, settle } = {}) =>
  mount(path, schema, api ?? (path.endsWith('/new') ? createApi() : editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' })), {
    bootstrap: boot,
    before: (window) => {
      if (define) defineForm(window, TAG, hooks)
      before?.(window)
    },
    settle,
  })

const container = (app, name = 'Pricing') => app.$(`[data-form-element="${name}"]`)
const stateOf = (app, name = 'Pricing') => container(app, name)?.dataset.formState ?? 'native'
const element = (app) => app.$(TAG)
const switchButton = (app, name = 'Pricing') => container(app, name)?.querySelector('button')
const saveBar = (app) => app.$('[role=region][aria-label=Save]').textContent
const tick = () => sleep(40)

test('the snapshot holds the bound fields with their state, frozen, and nothing else', async () => {
  const app = await open('/resources/articles/new')
  const el = element(app)
  assert.ok(el, 'the element mounted')
  assert.equal(stateOf(app), 'custom')
  const form = el.form
  assert.ok(Object.isFrozen(form) && Object.isFrozen(form.fields))
  assert.deepEqual(Object.keys(form.fields), ['quantity', 'stock', 'price', 'currency'], 'members only, in order')
  assert.equal('value' in form.fields.quantity, false, 'no value yet: absent')
  assert.equal(form.fields.quantity.label, 'quantity')
  assert.equal(form.fields.quantity.draft, null)
  assert.equal(form.fields.quantity.writable, true)
  assert.equal(form.fields.price.required, true)
  assert.equal(form.fields.quantity.required, false)
  assert.equal(form.fields.quantity.dirty, false)
  assert.equal(form.fields.quantity.choiceLabel, null)
  assert.deepEqual(form.fields.quantity.errors, [])
  assert.equal(form.fields.currency.choiceLabel, null)
  const schema = form.fields.quantity.schema
  assert.ok(Object.isFrozen(schema) && Object.isFrozen(schema['x-admin']), 'the schema is deep-frozen')
  assert.deepEqual(schema.type, ['integer', 'null'])
  for (const key of ['initial', 'version', 'labels', 'relations', 'abilities', 'links']) assert.equal(key in form, false, `no ${key}`)
  assert.equal(form.readOnly, false)
  assert.equal(form.busy, false)
  // Editing a member republishes: a new frozen snapshot with the same methods and schema objects.
  assert.deepEqual(form.set('quantity', 3), { ok: true })
  await tick()
  const next = el.form
  assert.ok(next !== form, 'a new snapshot')
  assert.ok(next.set === form.set && next.options === form.options, 'the same methods')
  assert.ok(next.fields.quantity.schema === schema, 'the same frozen schema across renders')
  assert.equal(next.fields.quantity.value, 3)
  assert.equal(next.fields.quantity.dirty, true)
  assert.equal(next.fields.currency.dirty, false)
  // Editing a field outside the binding doesn't republish it.
  const count = el.forms.length
  await app.type(app.fieldInput('title'), 'Hello')
  assert.equal(el.forms.length, count, 'an unrelated edit leaves the snapshot alone')
  assert.ok(app.fieldInput('title'), 'Basics renders native')
  assert.equal(app.fieldInput('quantity'), undefined, 'no native control for a member')
})

test('on edit the snapshot shows null and empty values, read-only members and the local error over the server\'s', async () => {
  const fields = pricingFields()
  fields.splice(3, 1, field('stock', { type: 'integer' }, { panel: 'Pricing', writable_on_update: false }))
  fields.push(field('note', { type: ['string', 'null'] }, { panel: 'Pricing' }), field('code', { type: 'string' }, { panel: 'Pricing' }))
  let patches = 0
  const app = await open('/resources/articles/records/1/edit', {
    schema: pricing({ fields }),
    api: editApi({ id: 1, title: 'A', quantity: null, stock: 5, price: '1.00', currency: 'EUR', note: null, code: '' }, () => {
      patches += 1
      return { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { quantity: ['Too many.'], title: ['Bad title.'] } } } }
    }),
  })
  const form = element(app).form
  assert.ok('value' in form.fields.quantity && form.fields.quantity.value === null, 'null is a value')
  assert.equal(form.fields.code.value, '')
  assert.equal(form.fields.stock.value, 5)
  assert.equal(form.fields.stock.writable, false, 'not writable on update')
  assert.equal(form.fields.quantity.writable, true)
  assert.deepEqual(form.set('stock', 6), { ok: false, code: 'not_writable' })
  form.set('quantity', 9)
  await app.submit()
  await sleep(150)
  assert.equal(patches, 1)
  const after = element(app).form
  assert.deepEqual(after.fields.quantity.errors.map((error) => [error.path, error.message]), [[[], 'Too many.']])
  assert.equal(JSON.stringify(after.fields.price.errors), '[]', 'no other field\'s errors')
  for (const entry of Object.values(after.fields)) assert.doesNotMatch(JSON.stringify(entry.errors), /Bad title/)
  // A draft that doesn't parse sets the local message, which hides the server's for that field.
  after.setDraft('quantity', '9x')
  await app.submit()
  await sleep(100)
  assert.equal(patches, 1, 'an invalid draft stops the save')
  const local = element(app).form.fields.quantity
  assert.equal(local.draft, '9x')
  assert.equal(local.errors.length, 1)
  assert.doesNotMatch(local.errors[0].message, /Too many/)
})

test('conditions hide members from the snapshot; a binding without members unmounts, comes back ready at once, and native stays native', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { panel: 'Basics' }),
    field('enabled', { type: 'boolean' }, { panel: 'Basics' }),
    field('currency', { type: 'string', enum: ['EUR', 'USD'] }, { panel: 'Pricing', visible_when: { op: 'eq', col: 'enabled', val: true } }),
    field('price', { type: ['string', 'null'], format: 'decimal' }, { panel: 'Pricing', kind: 'decimal', visible_when: { op: 'eq', col: 'enabled', val: true } }),
    field('discount', { type: ['integer', 'null'] }, { panel: 'Pricing', visible_when: { op: 'eq', col: 'currency', val: 'USD' } }),
  ]
  const app = await open('/resources/articles/new', { schema: pricing({ fields }) })
  assert.ok(element(app) === null && container(app) === null, 'no member shown: no element')
  await app.click(app.fieldInput('enabled'))
  const first = element(app)
  assert.ok(first, 'a member shown: the element mounts')
  assert.equal(stateOf(app), 'custom', 'ready at once')
  assert.ok(app.$('[data-form-element] .skeleton') === null, 'no placeholder')
  assert.deepEqual(Object.keys(first.form.fields), ['currency', 'price'])
  assert.deepEqual(first.form.set('currency', 'USD'), { ok: true })
  await tick()
  assert.deepEqual(Object.keys(element(app).form.fields), ['currency', 'price', 'discount'], 'a member shown by another member\'s edit')
  const shown = element(app).form
  assert.deepEqual(shown.set('discount', 5), { ok: true })
  assert.deepEqual(shown.set('currency', 'EUR'), { ok: true })
  await tick()
  assert.deepEqual(Object.keys(element(app).form.fields), ['currency', 'price'])
  assert.deepEqual(shown.set('discount', 6), { ok: false, code: 'unavailable' }, 'hidden: unavailable')
  // Every member hidden: the element unmounts and its `form` is stale.
  await app.click(app.fieldInput('enabled'))
  assert.ok(element(app) === null, 'unmounted')
  assert.deepEqual(shown.set('price', '1'), { ok: false, code: 'stale' })
  await app.click(app.fieldInput('enabled'))
  const again = element(app)
  assert.ok(again && again !== first, 'a new instance')
  assert.equal(stateOf(app), 'custom')
  assert.ok(again.form.set !== shown.set, 'a new mount, new methods')
  assert.equal(again.form.fields.currency.value, 'EUR', 'the draft is kept')
  // Native, once chosen, outlives the binding's unmounting.
  await app.click(switchButton(app))
  assert.equal(stateOf(app), 'native')
  await app.click(app.fieldInput('enabled'))
  await app.click(app.fieldInput('enabled'))
  assert.ok(container(app) === null && element(app) === null, 'still native')
  assert.ok(app.fieldInput('price'), 'the standard fields')
})

/** Runs `edit(app)` natively (after the switch) or through the element, saves, and returns the body as sent. */
async function bodyOf(path, row, schema, edit) {
  const app = await open(path, { schema, api: path.endsWith('/new') ? createApi() : editApi(row) })
  await edit(app)
  await tick()
  await app.submit()
  await sleep(100)
  return app.raws.at(-1) ?? '(nothing sent)'
}

test('the element\'s edits send the same bodies the standard fields send', async () => {
  const fields = [...pricingFields(), field('note', { type: ['string', 'null'] }, { panel: 'Pricing' }), field('gift', { type: ['boolean', 'null'] }, { panel: 'Pricing' })]
  fields.find((one) => one.title === 'note').default = 'hi'
  const schema = () => pricing({ fields: fields.map((one) => structuredClone(one)) })
  const native = async (app, steps) => {
    await app.click(switchButton(app))
    for (const [name, text] of steps) {
      const input = app.fieldInput(name)
      if (input.tagName === 'SELECT') await choose(app, input, [...input.options].find((option) => option.textContent === text).value)
      else await app.type(input, text)
    }
  }
  // Create: typed values, an enum, a cleared default; untouched nullable boolean.
  const created = {
    native: await bodyOf('/resources/articles/new', null, schema(), (app) => native(app, [['title', 'A'], ['quantity', '3'], ['stock', '0'], ['price', '12.50'], ['currency', 'USD'], ['note', '']])),
    element: await bodyOf('/resources/articles/new', null, schema(), async (app) => {
      await app.type(app.fieldInput('title'), 'A')
      const form = element(app).form
      for (const result of [form.set('quantity', 3), form.setDraft('stock', '0'), form.set('price', '12.50'), form.set('currency', 'USD'), form.setDraft('note', '')]) assert.deepEqual(result, { ok: true })
    }),
  }
  assert.equal(created.element, created.native)
  assert.equal(created.native, '{"title":"A","quantity":3,"stock":0,"price":"12.50","currency":"USD","note":null}')
  // Edit: each clearing, nullable and not, by `set(undefined)`, a blank draft and `set('')`.
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR', note: 'x', gift: true }
  const cleared = {
    native: await bodyOf('/resources/articles/records/1/edit', row, schema(), (app) => native(app, [['quantity', ''], ['stock', ''], ['price', ''], ['note', '']])),
    undefined: await bodyOf('/resources/articles/records/1/edit', row, schema(), async (app) => {
      const form = element(app).form
      for (const name of ['quantity', 'stock', 'price', 'note']) assert.deepEqual(form.set(name, undefined), name === 'note' ? { ok: true } : { ok: true }, name)
    }),
    blank: await bodyOf('/resources/articles/records/1/edit', row, schema(), async (app) => {
      const form = element(app).form
      for (const name of ['quantity', 'stock', 'price', 'note']) assert.deepEqual(form.setDraft(name, ''), { ok: true }, name)
    }),
    empty: await bodyOf('/resources/articles/records/1/edit', row, schema(), async (app) => {
      const form = element(app).form
      for (const name of ['price']) assert.deepEqual(form.set(name, ''), { ok: true }, name)
      form.set('quantity', null)
      form.setDraft('stock', '  ')
      form.setDraft('note', '')
    }),
  }
  assert.equal(cleared.native, '{"quantity":null,"note":null}', 'a non-nullable number and decimal cleared on edit are left out')
  assert.equal(cleared.undefined, cleared.native)
  assert.equal(cleared.blank, cleared.native)
  assert.equal(cleared.empty, cleared.native)
})

test('clearing a server default and a relation with a placeholder sends what the standard fields send', async () => {
  const relation = { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'articles', display_field: 'title' } }
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { panel: 'Basics' }),
    field('assignee', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'integer', server_value: 'default_actor_key' }),
    field('owner_id', { type: ['integer', 'null'] }, { panel: 'Pricing', ...relation, server_value: 'default_actor_key' }),
    field('editor_id', { type: ['integer', 'null'] }, { panel: 'Pricing', ...relation }),
  ]
  const api = (method, path, body) => (path.startsWith('/resources/articles/options') ? { body: { data: [{ value: 1, label: 'One' }, { value: 2, label: 'Two' }] } } : createApi()(method, path, body))
  // Each starts filled in (a related list's "New"), so clearing it is an edit the body shows.
  const send = async (edit) => {
    const app = await open('/resources/articles/new?fill[assignee]=2&fill[owner_id]=2&fill[editor_id]=2', { schema: pricing({ fields }), api })
    await app.type(app.fieldInput('title'), 'A')
    await edit(app)
    await tick()
    await app.submit()
    await sleep(100)
    return app.raws.at(-1) ?? '(nothing sent)'
  }
  const kept = await send(async () => {})
  assert.equal(kept, '{"title":"A","assignee":2,"owner_id":2,"editor_id":2}')
  const native = await send(async (app) => {
    await app.click(switchButton(app))
    await sleep(400)
    await app.type(app.fieldInput('assignee'), '')
    for (const name of ['owner_id', 'editor_id']) {
      const picker = group(app, name).querySelector('select')
      assert.match(picker.querySelector('option[value=""]').textContent, name === 'owner_id' ? /^Automatic$/ : /none/)
      await choose(app, picker, '')
    }
  })
  const custom = await send(async (app) => {
    const form = element(app).form
    for (const name of ['assignee', 'owner_id', 'editor_id']) assert.deepEqual(form.set(name, undefined), { ok: true }, name)
  })
  assert.equal(native, '{"title":"A","assignee":null,"editor_id":null}', 'the placeholder relation is left out, so the server fills it in')
  assert.equal(custom, native)
})

/** The articles with a member of every supported kind in "Pricing". */
const everyKind = () => [
  ...pricingFields(),
  field('ratio', { type: ['number', 'null'] }, { panel: 'Pricing' }),
  field('starts_on', { type: ['string', 'null'], format: 'date' }, { panel: 'Pricing' }),
  field('opens_at', { type: ['string', 'null'], format: 'time' }, { panel: 'Pricing', kind: 'time' }),
  field('starts_at', { type: ['string', 'null'] }, { panel: 'Pricing', kind: 'date_time' }),
  field('note', { type: ['string', 'null'] }, { panel: 'Pricing' }),
  field('active', { type: ['boolean', 'null'] }, { panel: 'Pricing' }),
  field('owner_id', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'articles', display_field: 'title' } }),
]

test('refused edits name their reason and change nothing; accepted ones store what the native control stores', async () => {
  const app = await open('/resources/articles/new', { schema: pricing({ fields: everyKind() }) })
  const el = element(app)
  const form = el.form
  const refusals = [
    [form.set('title', 'x'), 'unavailable'],
    [form.set('nope', 1), 'unavailable'],
    [form.setDraft('nope', '1'), 'unavailable'],
    [form.reset('id'), 'unavailable'],
    [form.set('quantity', '3'), 'invalid_value'],
    [form.set('currency', 'GBP'), 'invalid_value'],
    [form.set('price', 1.5), 'invalid_value'],
    [form.set('quantity', { digits: '1.5' }), 'invalid_value'],
    [form.set('quantity', 1.5), 'invalid_value'],
    [form.set('starts_on', '2026-02-30'), 'invalid_value'],
    [form.set('opens_at', '24:00'), 'invalid_value'],
    [form.set('starts_at', '2026-05-01T10:00Z'), 'invalid_value'],
    [form.setDraft('currency', 'EUR'), 'invalid_value'],
    [form.setDraft('quantity', 3), 'invalid_value'],
    [form.set('note', 5), 'invalid_value'],
    [form.set('stock', null), 'invalid_value'],
    [form.set('quantity', 9007199254740993), 'lossy'],
    [form.set('owner_id', 9007199254740993), 'lossy'],
  ]
  for (const [result, code] of refusals) assert.deepEqual(result, { ok: false, code })
  await tick()
  assert.equal(el.forms.length, 1, 'no refusal changed the snapshot')
  assert.doesNotMatch(saveBar(app), /Unsaved/, 'nor the dirty count')
  const ok = (result) => assert.deepEqual(result, { ok: true })
  ok(form.set('quantity', { digits: '-0' }))
  ok(form.setDraft('starts_at', '2026-05-01 10:00'))
  ok(form.setDraft('ratio', '0x10'))
  ok(form.set('note', ''))
  ok(form.set('active', null))
  ok(form.set('owner_id', null))
  ok(form.setDraft('opens_at', '09:30'))
  await tick()
  let fields = element(app).form.fields
  assert.ok(Object.is(fields.quantity.value, 0), '-0 is 0')
  assert.equal(fields.starts_at.value, '2026-05-01T10:00')
  assert.equal(fields.ratio.draft, '0x10', 'not a number the native field reads: a draft')
  assert.equal('value' in fields.ratio, false)
  assert.equal(fields.note.value, '')
  assert.equal(fields.active.value, null)
  assert.equal(fields.owner_id.value, null)
  assert.equal(fields.opens_at.value, '09:30')
  ok(form.setDraft('note', ''))
  ok(form.setDraft('quantity', '  '))
  await tick()
  fields = element(app).form.fields
  assert.equal(fields.note.value, null, 'a blank draft of a nullable text is null')
  assert.equal(fields.quantity.value, null, 'a blank draft of a nullable number is cleared')
  // After the switch every method of every snapshot is stale.
  await app.click(switchButton(app))
  assert.deepEqual(form.set('quantity', 1), { ok: false, code: 'stale' })
  assert.deepEqual(form.reset('quantity'), { ok: false, code: 'stale' })
  assert.deepEqual(await form.options('owner_id', ''), { ok: false, code: 'stale' })
})

test('a save in flight answers busy, readonly_when answers not_writable', async () => {
  const fields = pricingFields()
  fields.splice(4, 1, field('price', { type: 'string', format: 'decimal' }, { panel: 'Pricing', kind: 'decimal', required: true, readonly_when: { op: 'eq', col: 'currency', val: 'USD' } }))
  const app = await open('/resources/articles/new', { schema: pricing({ fields }), api: createApi(() => ({ status: 201, body: written({ id: 7 }), delay: 500 })) })
  const form = element(app).form
  assert.deepEqual(form.set('price', '2.00'), { ok: true })
  assert.deepEqual(form.set('currency', 'USD'), { ok: true })
  await tick()
  assert.equal(element(app).form.fields.price.writable, false, 'held by readonly_when')
  assert.deepEqual(form.set('price', '3.00'), { ok: false, code: 'not_writable' })
  assert.deepEqual(form.set('currency', 'EUR'), { ok: true })
  await tick()
  await app.submit()
  await sleep(60)
  assert.equal(element(app).form.busy, true)
  assert.deepEqual(form.set('quantity', 2), { ok: false, code: 'busy' })
})

test('an edit in the same moment as the save is refused busy, before any render', async () => {
  let fail = true
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }
  const app = await open('/resources/articles/records/1/edit', {
    api: editApi(row, (method, body) => (fail ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { quantity: ['Too many.'] } } }, delay: 200 } : { body: written({ ...row, ...body }), delay: 200 })),
  })
  const form = element(app).form
  assert.deepEqual(form.set('quantity', 3), { ok: true })
  // The submit and the edit in one tick: nothing renders between them.
  app.$('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  assert.deepEqual(form.set('price', '2.00'), { ok: false, code: 'busy' }, 'the save already started')
  await sleep(60)
  assert.equal(element(app).form.busy, true)
  assert.equal(element(app).form.fields.price.value, '1.00', 'the snapshot shows what is being saved')
  await sleep(300)
  assert.equal(app.raws.at(-1), '{"quantity":3}', 'the request carried the draft as it was')
  assert.equal(element(app).form.busy, false, 'a failed save frees the form')
  assert.deepEqual(element(app).form.set('price', '2.00'), { ok: true })
  fail = false
  await sleep(40)
  await app.submit()
  await sleep(400)
  assert.equal(app.raws.at(-1), '{"quantity":3,"price":"2.00"}')
})

test('the preview dialog\'s Save and the conflict dialog\'s Overwrite hold the form busy from their first moment too', async () => {
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }
  const schema = pricing()
  schema.resources[0].preview_changes = true
  const previewed = await open('/resources/articles/records/1/edit', {
    schema,
    api: editApi(row, (method, body, path) => (path.endsWith('/dry-run') ? { body: { status: 'dry_run', op: 'update', changes: [], changes_hidden: 0, confirmation: false } } : { body: written({ ...row, ...body }), delay: 200 })),
  })
  assert.deepEqual(element(previewed).form.set('stock', 13), { ok: true })
  await tick()
  await previewed.click(previewed.$('form button[data-submit=preview]'))
  await sleep(100)
  const save = [...previewed.$$('[role=dialog]').at(-1).querySelectorAll('button')].find((button) => button.textContent.trim() === 'Save changes')
  const form = element(previewed).form
  save.click()
  assert.deepEqual(form.set('price', '2.00'), { ok: false, code: 'busy' }, 'the preview\'s save already started')
  await sleep(400)
  assert.equal(previewed.raws.filter((raw) => raw !== null).at(-1), '{"stock":13}')

  let conflicted = false
  const overwritten = await open('/resources/articles/records/1/edit', {
    api: editApi(row, (method, body) => {
      if (!conflicted) {
        conflicted = true
        return { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
      }
      return { body: written({ ...row, ...body }), delay: 200 }
    }),
  })
  assert.deepEqual(element(overwritten).form.set('stock', 13), { ok: true })
  await tick()
  await overwritten.submit()
  await sleep(200)
  const overwrite = overwritten.button('Overwrite with mine')
  assert.ok(overwrite, 'the conflict offers an overwrite')
  const again = element(overwritten).form
  overwrite.click()
  assert.deepEqual(again.set('price', '2.00'), { ok: false, code: 'busy' }, 'the overwrite already started')
  await sleep(400)
  assert.equal(overwritten.raws.at(-1), '{"stock":13}')
})

test('a form with no element, submitted twice in one moment, saves once', async () => {
  const app = await open('/resources/articles/records/1/edit', { schema: pricing({ panels: [panel('Basics'), panel('Pricing')] }), define: false })
  await app.type(app.fieldInput('title'), 'B')
  const submit = () => app.$('form').dispatchEvent(new app.dom.window.Event('submit', { bubbles: true, cancelable: true }))
  submit()
  submit()
  await sleep(300)
  assert.equal(app.writes().filter((call) => call.method === 'PATCH').length, 1, 'one save')
})

test('a read-only session refuses every edit, a form element\'s and the native fields\' alike, and sends nothing', async () => {
  const actor = { id: 'user:3', display_name: 'Mia Moreau', impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: true, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } }
  for (const path of ['/resources/articles/records/1/edit', '/resources/articles/new']) {
    const app = await open(path, { schema: pricing({ actor }) })
    const form = element(app).form
    assert.equal(form.readOnly, true, path)
    assert.equal(form.fields.quantity.writable, false)
    assert.deepEqual(form.set('quantity', 1), { ok: false, code: 'read_only' })
    assert.deepEqual(form.setDraft('quantity', '1'), { ok: false, code: 'read_only' })
    assert.deepEqual(form.reset('quantity'), { ok: false, code: 'read_only' })
    // The native fields of the other panels show their values read-only, as the element's do.
    const title = app.fieldInput('title')
    assert.ok(title && title.readOnly && !title.disabled, `${path}: the native fields are read-only, not disabled`)
    await app.type(title, 'Changed')
    await app.submit()
    await sleep(150)
    assert.deepEqual(app.writes().filter((call) => call.method === 'PATCH' || call.method === 'POST'), [], `${path}: nothing is sent`)
  }
})

test('a session that may write: the element edits, the native fields are editable, and Save sends', async () => {
  const actor = { id: 'user:3', display_name: 'Mia Moreau', impersonated_by: { id: 'user:2', name: 'Lena Lambert' }, impersonation: { read_only: false, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } }
  const app = await open('/resources/articles/records/1/edit', { schema: pricing({ actor }) })
  const form = element(app).form
  assert.equal(form.readOnly, false)
  assert.equal(form.fields.quantity.writable, true)
  assert.deepEqual(form.set('quantity', 1), { ok: true })
  const title = app.fieldInput('title')
  assert.ok(title && !title.readOnly && !title.disabled)
  assert.ok(app.$('[data-read-only-reason]') === null)
})

/** Holds the thread for `ms`, as a slow `connectedCallback` does. */
const block = (ms) => {
  const until = performance.now() + ms
  while (performance.now() < until) { /* a slow connection */ }
}

test('the deadline counts from the mount: a slow connection that calls ready() late gives way, and one that never does gives way on time', async () => {
  const late = await open('/resources/articles/new', { hooks: { connect: () => block(300) }, before: (window) => { window.__backroomFormReadyMs = 200 } })
  await tick()
  assert.equal(stateOf(late), 'native', 'ready() after the deadline is too late')
  assert.ok(late.fieldInput('quantity'))

  let connected = 0
  const slow = await open('/resources/articles/new', {
    hooks: { ready: false, connect: () => { connected = performance.now(); block(300) } },
    before: (window) => { window.__backroomFormReadyMs = 400 },
    settle: 0,
  })
  while (!connected) await sleep(10)
  await sleep(Math.max(0, connected + 550 - performance.now()))
  assert.equal(stateOf(slow), 'native', 'the timer waits only for what is left of the deadline')
})

test('a pending element is inert and refused busy until ready(); an edit right after ready() is accepted', async () => {
  const app = await open('/resources/articles/new', { hooks: { ready: false } })
  const el = element(app)
  assert.equal(stateOf(app), 'pending')
  const wrapper = el.parentElement.parentElement
  assert.ok(wrapper.hasAttribute('inert') && wrapper.getAttribute('aria-hidden') === 'true', 'inert and hidden')
  assert.deepEqual(el.form.set('quantity', 1), { ok: false, code: 'busy' })
  assert.ok(switchButton(app), 'the switch shows while pending')
  el.form.ready()
  assert.deepEqual(el.form.set('quantity', 2), { ok: true }, 'accepted at once')
  await tick()
  assert.equal(stateOf(app), 'custom')
  assert.ok(!wrapper.hasAttribute('inert'), 'usable')
  assert.equal(el.form.fields.quantity.value, 2)
})

/** Runs `fn` in a runtime without `JSON.rawJSON`, whose `JSON.parse` gives a reviver no source text. */
async function withoutRawJson(fn) {
  const raw = Object.getOwnPropertyDescriptor(JSON, 'rawJSON')
  const parse = JSON.parse
  delete JSON.rawJSON
  JSON.parse = function (text, reviver) {
    return typeof reviver === 'function' ? parse(text, function (key, value) { return reviver.call(this, key, value) }) : parse(text)
  }
  try {
    return await fn()
  } finally {
    if (raw) Object.defineProperty(JSON, 'rawJSON', raw)
    JSON.parse = parse
  }
}

/** Values `exactJson` must write exactly as `JSON.stringify` does, one per rule of the writer. */
const writerTable = (window) => {
  const sym = Symbol('s')
  const keyed = { toJSON(key) { return `key:${key}` } }
  return [
    null, true, false, 0, -0, 1.5, -12, 1e21, 5e-7, NaN, Infinity, -Infinity, '', 'plain', 'quote " and \\ and \n and   and 😀', '\ud800',
    [], {}, [1, 'a', null], { a: 1, b: [true, { c: 'd' }] },
    [undefined, () => 1, sym], { a: undefined, b: () => 1, c: sym, [sym]: 1, d: 2 },
    new Date(Date.UTC(2026, 4, 1, 10, 0, 0)), { at: new Date(0) }, keyed, { nested: keyed, list: [keyed] },
    new Number(3), new String('s'), new Boolean(false), [new Number(NaN), new String('x')],
    { toJSON() { return undefined } }, [{ toJSON() { return undefined } }], { toJSON() { return { deep: [1, undefined] } } },
    Object.create(null), Object.assign(Object.create({ inherited: 1 }), { own: 2 }), { 2: 'b', 1: 'a', z: 0 },
    new window.Map([[1, 2]]), new window.Set([1]), [[[]]],
    // Holes in a sparse array write `null`.
    [, 1], new Array(3), { list: [1, , 3] },
    // The SPA's request bodies.
    { title: 'Hello', tags: ['red', 'blue'], flags: [true, false], meta: { a: 1 }, featured: false },
    { ids: [1, 2, 3], input: { note: null } }, { summary: '' }, { data: [{ id: 1, position: 0 }] },
  ]
}

test('without JSON.rawJSON, exact integers reach the wire, the changed-only diff sees them, and the writer matches JSON.stringify elsewhere', async () => {
  await withoutRawJson(async () => {
    // A create: digits and a bigint.
    const created = await open('/resources/articles/new')
    const form = element(created).form
    assert.deepEqual(form.set('quantity', { digits: '9007199254740993' }), { ok: true })
    assert.deepEqual(form.set('stock', 9007199254740995n), { ok: true })
    assert.deepEqual(form.set('price', '12.50'), { ok: true })
    await tick()
    assert.equal(element(created).form.fields.quantity.value.digits, '9007199254740993', 'an exact integer, copied')
    assert.ok(Object.isFrozen(element(created).form.fields.quantity.value))
    await created.submit()
    await sleep(100)
    assert.match(created.raws.at(-1), /"quantity":9007199254740993,"stock":9007199254740995,"price":"12\.50"/)
    // The writer and JSON.stringify agree wherever no exact integer is involved.
    const { exactJson, ExactInteger } = created.dom.window.__backroomJson
    for (const value of writerTable(created.dom.window)) assert.equal(exactJson(value), JSON.stringify(value), `${String(JSON.stringify(value))}`)
    assert.equal(exactJson(undefined), JSON.stringify(undefined))
    assert.throws(() => exactJson(1n), TypeError)
    assert.throws(() => exactJson({ a: [1n] }), TypeError)
    assert.equal(exactJson(new ExactInteger('9007199254740993')), '9007199254740993')
    assert.equal(exactJson({ id: new ExactInteger('-9007199254740993'), list: [new ExactInteger('18446744073709551615')] }), '{"id":-9007199254740993,"list":[18446744073709551615]}')

    // An edit from …992 to …993 is a change, sent exactly, and survives the switch to the standard fields.
    const body = JSON.stringify({ data: { id: 1, title: 'A', quantity: 1, stock: 5, price: '12.50', currency: 'EUR' }, labels: {}, version: 'v1', actions: RECORD_ACTIONS }).replace('"quantity":1,', '"quantity":9007199254740992,')
    const edited = await open('/resources/articles/records/1/edit', {
      api: (method, path, sent) => {
        if (shellRead(method, path)) return incidental(method, path)
        if (method === 'GET' && path.startsWith('/resources/articles/records/1')) return { body }
        if (method === 'PATCH') return { body: written({ id: 1, ...sent }) }
        return incidental(method, path)
      },
    })
    const editing = element(edited).form
    assert.deepEqual(editing.set('quantity', { digits: '9007199254740993' }), { ok: true })
    await tick()
    await edited.click(switchButton(edited))
    assert.equal(edited.fieldInput('quantity').value, '9007199254740993', 'the standard field shows the digits')
    assert.equal(edited.fieldInput('price').value, '12.50')
    await edited.submit()
    await sleep(100)
    assert.equal(edited.raws.at(-1), '{"quantity":9007199254740993}')
  })
})

test('an exact integer choice stays selected, from the element and after the switch', async () => {
  const schema = pricing({ fields: [...pricingFields(), field('level', { type: 'integer', enum: [1, 9007199254740000] }, { panel: 'Pricing' })] })
  const text = JSON.stringify(schema).replace('9007199254740000', '9007199254740993')
  const app = await mount('/resources/articles/new', () => ({ __reply: { status: 200, body: text } }), createApi(), { bootstrap: EAGER, before: (window) => defineForm(window) })
  const form = element(app).form
  assert.deepEqual(form.set('level', { digits: '9007199254740992' }), { ok: false, code: 'invalid_value' }, 'not …993')
  assert.deepEqual(form.set('level', 9007199254740993n), { ok: true })
  await tick()
  assert.equal(element(app).form.fields.level.value.digits, '9007199254740993')
  await app.click(switchButton(app))
  const select = app.fieldInput('level')
  assert.equal(select.value, '1', 'the exact choice is selected')
})

test('text that doesn\'t parse is a draft: dirty, it stops the save, shows as text after the switch, and commits on blur once fixed', async () => {
  const app = await open('/resources/articles/records/1/edit', { api: editApi({ id: 1, title: 'A', quantity: 4, stock: 12, price: '1.00', currency: 'EUR' }) })
  const form = element(app).form
  assert.deepEqual(form.setDraft('stock', '12x'), { ok: true })
  await tick()
  let stock = element(app).form.fields.stock
  assert.equal(stock.draft, '12x')
  assert.equal(stock.value, 12, 'the value stays')
  assert.equal(stock.dirty, true)
  assert.match(saveBar(app), /Unsaved changes \(1\)/)
  // `reset` restores the start value and its untouched state.
  assert.deepEqual(form.reset('stock'), { ok: true })
  await tick()
  stock = element(app).form.fields.stock
  assert.equal(stock.draft, null)
  assert.equal(stock.dirty, false)
  assert.doesNotMatch(saveBar(app), /Unsaved/)
  form.setDraft('stock', '12x')
  await tick()
  await app.submit()
  assert.equal(app.writes().length, 0, 'Save stops')
  assert.match(app.$('[data-error-summary]').textContent, /stock/)
  await app.click(app.button('Preview changes'))
  assert.equal(app.writes().length, 0, 'Preview stops')
  app.dom.window.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true, cancelable: true }))
  await sleep(100)
  assert.equal(app.writes().length, 0, '⌘S stops')
  assert.equal(element(app).form.fields.stock.errors.length, 1, 'the element sees the message')
  await app.click(switchButton(app))
  const input = app.fieldInput('stock')
  assert.equal(input.type, 'text', 'a text input while the draft lasts')
  assert.equal(input.value, '12x')
  await app.type(input, '13')
  input.dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  await tick()
  assert.equal(app.fieldInput('stock').type, 'number', 'committed: the number input again')
  assert.equal(app.fieldInput('stock').value, '13')
  assert.ok(app.$('[data-error-summary]') === null, 'the message is gone')
  await app.submit()
  await sleep(100)
  assert.equal(app.raws.at(-1), '{"stock":13}')
})

test('an element\'s draft or reset closes an open preview, whether its answer landed or not', async () => {
  let delay = 0
  const answer = { status: 'dry_run', op: 'update', changes: [{ field: 'stock', before: 12, after: 13 }], changes_hidden: 0, confirmation: false }
  const app = await open('/resources/articles/records/1/edit', {
    api: editApi({ id: 1, title: 'A', quantity: 4, stock: 12, price: '1.00', currency: 'EUR' }, (method, body, path) => (path.endsWith('/dry-run') ? { body: answer, delay } : undefined)),
  })
  const dialog = () => app.$$('[role=dialog]').at(-1) ?? null
  assert.deepEqual(element(app).form.set('stock', 13), { ok: true })
  await tick()
  await app.click(app.button('Preview changes'))
  await sleep(50)
  assert.ok(dialog() !== null && app.$('[data-preview]') !== null, 'the answer is shown')
  assert.deepEqual(element(app).form.setDraft('stock', '13x'), { ok: true })
  await tick()
  assert.ok(dialog() === null, 'a draft closes the landed answer')
  // A reset while the answer is on its way: the late answer shows nothing.
  assert.deepEqual(element(app).form.set('stock', 14), { ok: true })
  await tick()
  delay = 300
  await app.click(app.button('Preview changes'))
  assert.ok(dialog() !== null, 'open while it waits')
  assert.deepEqual(element(app).form.reset('stock'), { ok: true })
  await sleep(400)
  assert.ok(dialog() === null && app.$('[data-preview]') === null, 'a reset closes it, and the late answer stays closed')
  assert.equal(app.writes().filter((call) => !call.path.endsWith('/dry-run')).length, 0, 'nothing saved')
})

/** Deliveries: a country, a city chosen within it, a provider-listed warehouse, and two switches. */
const deliveryFields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }, { panel: 'Basics' }),
  field('local', { type: 'boolean' }, { panel: 'Pricing' }),
  field('locked', { type: 'boolean' }, { panel: 'Pricing' }),
  field('country_id', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'countries', display_field: 'name' } }),
  field('city_id', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'cities', display_field: 'name' }, picker: { purpose: 'write', with: ['country_id'] }, visible_when: { op: 'eq', col: 'local', val: true }, readonly_when: { op: 'eq', col: 'locked', val: true } }),
  field('warehouse', { type: ['string', 'null'] }, { panel: 'Pricing', options: 'dynamic' }),
  field('bin', { type: ['string', 'null'] }, { panel: 'Pricing', options: 'dynamic' }),
  field('zone_id', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'zones', display_field: 'name' }, writable_on_update: false }),
]

function deliveries({ delay = () => 0 } = {}) {
  const cities = { 1: [{ value: 1, label: 'Amsterdam' }, { value: 2, label: 'Utrecht' }], 2: [{ value: 3, label: 'Berlin' }] }
  const hubs = [{ value: 'north', label: 'North hub' }, { value: 'south', label: 'South hub' }, { value: 'east', label: 'East' }]
  return (method, path, body) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (path.startsWith('/resources/articles/options?field=city_id')) {
      const params = new URLSearchParams(path.split('?')[1])
      return { body: { data: (cities[params.get('with[country_id]')] ?? []).filter((city) => city.label.includes(params.get('q') ?? '')) }, delay: delay(params) }
    }
    if (path.startsWith('/resources/articles/options?field=warehouse')) return { body: { data: hubs } }
    if (path.startsWith('/resources/articles/options?field=bin')) return { status: 500, body: { error: { code: 'internal_error', message: 'The bins are down.' } } }
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 1, label: 'NL' }, { value: 2, label: 'DE' }] } }
    if (method === 'GET' && path.startsWith('/resources/articles/records/4')) return { body: { data: { id: 4, title: 'D', local: true, locked: false, country_id: 1, city_id: 1, warehouse: 'north', bin: null, zone_id: 5 }, labels: {}, version: 'v1', actions: RECORD_ACTIONS } }
    if (method === 'PATCH') return { body: written({ id: 4, ...body }) }
    return incidental(method, path)
  }
}

const optionReads = (app, name) => app.calls.filter((call) => call.path.startsWith(`/resources/articles/options?field=${name}`)).map((call) => call.path)

test('a relation\'s choices come from the request its picker sends, in sequence, and hand out labels', async () => {
  let slow = false
  const app = await open('/resources/articles/records/4/edit', { schema: pricing({ fields: deliveryFields() }), api: deliveries({ delay: () => (slow ? 200 : 0) }) })
  const form = element(app).form
  assert.equal(form.fields.city_id.value, 1)
  assert.equal(form.fields.city_id.choiceLabel, null, 'a key with no label yet')
  assert.equal(optionReads(app, 'city_id').length, 0, 'nothing read before the element asks')
  const reply = await form.options('city_id', '')
  assert.deepEqual(reply, { ok: true, choices: [{ value: 1, label: 'Amsterdam' }, { value: 2, label: 'Utrecht' }] })
  assert.ok(Object.isFrozen(reply.choices) && Object.isFrozen(reply.choices[0]))
  const sent = optionReads(app, 'city_id')
  assert.deepEqual(sent, ['/resources/articles/options?field=city_id&purpose=set&id=4&limit=50&with%5Bcountry_id%5D=1'])
  await tick()
  assert.equal(element(app).form.fields.city_id.choiceLabel, 'Amsterdam', 'the handed-out label, without another edit')
  // Refusals that send nothing.
  assert.deepEqual(await form.options('zone_id', ''), { ok: false, code: 'not_writable' })
  assert.deepEqual(await form.options('local', ''), { ok: false, code: 'invalid_value' })
  assert.deepEqual(await form.options('title', ''), { ok: false, code: 'unavailable' })
  assert.equal(optionReads(app, 'zone_id').length, 0)
  // A newer call supersedes an older one; a controller change supersedes a waiting one.
  slow = true
  const older = form.options('city_id', 'A')
  const newer = form.options('city_id', 'U')
  assert.deepEqual(await older, { ok: false, code: 'stale' })
  assert.deepEqual(await newer, { ok: true, choices: [{ value: 2, label: 'Utrecht' }] })
  const waiting = form.options('city_id', '')
  assert.deepEqual(form.set('country_id', 2), { ok: true })
  assert.deepEqual(await waiting, { ok: false, code: 'stale' })
  // Right after a controller's edit, a call reads the new controller.
  slow = false
  assert.deepEqual(form.set('country_id', 1), { ok: true })
  await form.options('city_id', 'x')
  assert.match(optionReads(app, 'city_id').at(-1), /with%5Bcountry_id%5D=1/)
  assert.deepEqual(form.set('country_id', 2), { ok: true })
  assert.deepEqual(await form.options('city_id', ''), { ok: true, choices: [{ value: 3, label: 'Berlin' }] })
  assert.match(optionReads(app, 'city_id').at(-1), /with%5Bcountry_id%5D=2/)
  // No controller: no choices, no request.
  const before = optionReads(app, 'city_id').length
  assert.deepEqual(form.set('country_id', null), { ok: true })
  assert.deepEqual(await form.options('city_id', 'x'), { ok: true, choices: [] })
  assert.equal(optionReads(app, 'city_id').length, before)
  // The mount ending settles a waiting call.
  form.set('country_id', 1)
  slow = true
  const pending = form.options('city_id', '')
  await app.click(switchButton(app))
  assert.deepEqual(await pending, { ok: false, code: 'stale' })
})

test('the picker\'s own request is the one the element sends', async () => {
  const app = await open('/resources/articles/records/4/edit', { schema: pricing({ fields: deliveryFields() }), api: deliveries() })
  await element(app).form.options('city_id', '')
  const mine = optionReads(app, 'city_id')
  await app.click(switchButton(app))
  await sleep(400)
  assert.deepEqual(optionReads(app, 'city_id').slice(1, 2), mine, 'the standard picker sends the same')
})

test('a provider list is read once and filtered; a failed read fails; hidden or held members settle their waiting call and remember nothing', async () => {
  let slow = 0
  const app = await open('/resources/articles/records/4/edit', { schema: pricing({ fields: deliveryFields() }), api: deliveries({ delay: () => slow }) })
  const form = element(app).form
  assert.deepEqual(await form.options('warehouse', '  nor '), { ok: true, choices: [{ value: 'north', label: 'North hub' }] }, 'trimmed, case-blind, under 20 choices too')
  assert.deepEqual((await form.options('warehouse', '')).choices.map((choice) => choice.value), ['north', 'south', 'east'])
  assert.equal(optionReads(app, 'warehouse').length, 1, 'read once')
  await tick()
  assert.equal(element(app).form.fields.warehouse.choiceLabel, 'North hub')
  const failed = await form.options('bin', '')
  assert.equal(failed.ok, false)
  assert.equal(failed.code, 'failed')
  assert.match(failed.message, /bins are down/)
  // An existing key never offered keeps its value through a save.
  assert.equal(element(app).form.fields.city_id.choiceLabel, null)
  await app.type(app.fieldInput('title'), 'New')
  await app.submit()
  await sleep(100)
  assert.equal(app.raws.at(-1), '{"title":"New"}')
})

test('a member hidden or held while its call waits settles it, and the late reply hands out nothing', async () => {
  const app = await open('/resources/articles/new', { schema: pricing({ fields: deliveryFields() }), api: deliveries({ delay: () => 300 }) })
  const form = element(app).form
  for (const result of [form.set('local', true), form.set('country_id', 1)]) assert.deepEqual(result, { ok: true })
  // Hidden by a condition while the binding stays mounted for the other members.
  const hidden = form.options('city_id', 'U')
  assert.deepEqual(form.set('local', false), { ok: true })
  assert.deepEqual(await Promise.race([hidden, sleep(150).then(() => 'still waiting')]), { ok: false, code: 'unavailable' }, 'at once, not when the reply lands')
  assert.match(optionReads(app, 'city_id')[0], /purpose=create&limit=50&q=U|purpose=create&q=U&limit=50/)
  await sleep(400)
  assert.deepEqual(form.set('local', true), { ok: true })
  assert.deepEqual(form.set('city_id', 2), { ok: true })
  await tick()
  assert.equal(element(app).form.fields.city_id.choiceLabel, null, 'the late reply handed out no label')
  // Held by readonly_when, which on a create reads the draft.
  const held = form.options('city_id', 'A')
  assert.deepEqual(form.set('locked', true), { ok: true })
  assert.deepEqual(await Promise.race([held, sleep(150).then(() => 'still waiting')]), { ok: false, code: 'not_writable' })
  await sleep(400)
  assert.equal(element(app).form.fields.city_id.choiceLabel, null)
  assert.equal(element(app).form.fields.city_id.writable, false)
})

test('an element\'s unparsed text in an amount kept in cents is shown, never read, by the standard field', async () => {
  const fields = pricingFields().map((entry) => (entry['x-admin'].name === 'stock' ? field('stock', { type: 'integer' }, { panel: 'Pricing', display: { type: 'currency', code: 'EUR', minor_units: true } }) : entry))
  for (const text of ['12x', '45.5']) {
    const app = await open('/resources/articles/records/1/edit', { schema: pricing({ fields }) })
    assert.deepEqual(element(app).form.setDraft('stock', text), { ok: true })
    await tick()
    await app.click(switchButton(app))
    assert.equal(app.fieldInput('stock').value, text, 'nothing typed is lost')
    await app.submit()
    assert.deepEqual(app.writes(), [])
    assert.match(group(app, 'stock').textContent, /Enter an amount such as/)
    await app.type(app.fieldInput('stock'), '45')
    await app.submit()
    assert.deepEqual(app.writes().map((write) => write.body), [{ stock: 4500 }])
  }
})

test('each failure falls back to the standard fields, keeping the draft, and a late definition changes nothing', async () => {
  const cases = [
    ['the deadline', { define: false }, async () => {}],
    ['no ready()', { hooks: { ready: false } }, async () => {}],
    ['a throwing constructor', { hooks: { construct() { throw new Error('no') } } }, async () => {}],
    ['a throwing setter on a later form', { hooks: { setForm(el) { if (el.forms.length) throw new Error('no') } } }, async (app) => element(app).form.set('quantity', 3)],
    ['decline() while pending', { hooks: { ready: false } }, async (app) => element(app).form.decline('not today')],
    ['decline() after ready()', {}, async (app) => { element(app).form.set('quantity', 3); element(app).form.decline('lost the server') }],
    ['the switch', {}, async (app) => { element(app).form.set('quantity', 3); await app.click(switchButton(app)) }],
  ]
  for (const [cause, options, act] of cases) {
    const app = await open('/resources/articles/new', { ...options, before: (window) => { window.__backroomFormReadyMs = 700 } })
    await app.type(app.fieldInput('title'), 'Kept')
    await act(app)
    await sleep(cause.includes('ready()') || cause === 'the deadline' ? 800 : 100)
    assert.equal(stateOf(app), 'native', cause)
    assert.ok(element(app) === null, `${cause}: the element is gone`)
    assert.equal(app.fieldInput('title').value, 'Kept', `${cause}: the draft stays`)
    if (cause.includes('setter') || cause.includes('after') || cause.includes('switch')) assert.equal(app.fieldInput('quantity').value, '3', `${cause}: the element's edit stays`)
    assert.ok(app.fieldInput('price'), `${cause}: the standard fields`)
    if (cause === 'the deadline') {
      defineForm(app.dom.window)
      await sleep(100)
      assert.equal(stateOf(app), 'native', 'a late definition leaves native in place')
      assert.ok(element(app) === null)
    }
  }
})

test('an element leaving the page can\'t write the draft: after Reload, and when its setter throws', async () => {
  // Reload: the old element's form is retired before it is detached.
  let patches = 0
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }
  const left = []
  const app = await open('/resources/articles/records/1/edit', {
    api: editApi(row, () => {
      patches += 1
      return { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } }
    }),
    hooks: { disconnect: (el) => left.push(el.form.set('quantity', 99)) },
  })
  element(app).form.set('quantity', 9)
  await app.submit()
  await sleep(150)
  await app.click(app.button('Reload'))
  assert.deepEqual(left, [{ ok: false, code: 'stale' }], 'the leaving element was told stale')
  assert.equal(element(app).form.fields.quantity.value, 4, 'the reloaded draft is untouched')

  // A throwing setter: the element gives way, retired before it is detached, and focus in it
  // moves to the standard fields.
  const gone = []
  const broken = await open('/resources/articles/new', {
    hooks: {
      connect: (el) => { el.tabIndex = 0 },
      setForm: (el) => { if (el.forms.length) throw new Error('no') },
      disconnect: (el) => gone.push(el.form.set('quantity', 99)),
    },
  })
  const el = element(broken)
  el.focus()
  assert.ok(broken.dom.window.document.activeElement === el)
  el.form.set('quantity', 3)
  await sleep(100)
  assert.equal(stateOf(broken), 'native')
  assert.ok(broken.dom.window.document.activeElement === broken.fieldInput('quantity'), 'focus moved to the first standard field')
  assert.deepEqual(gone, [{ ok: false, code: 'stale' }])
  assert.equal(broken.fieldInput('quantity').value, '3', 'the draft is the element\'s last accepted edit')

  // A connection that throws after `ready()`: the failed mount retires the form before it
  // detaches the element.
  const dropped = []
  const failed = await open('/resources/articles/records/1/edit', {
    hooks: {
      ready: false,
      connect: (el) => {
        el.form.ready()
        throw new Error('no connection')
      },
      disconnect: (el) => dropped.push(el.form.set('quantity', 99)),
    },
  })
  await sleep(100)
  assert.equal(stateOf(failed), 'native')
  assert.deepEqual(dropped, [{ ok: false, code: 'stale' }], 'the failed element was told stale')
  assert.equal(failed.fieldInput('quantity').value, '4', 'the standard field shows the record\'s value')
})

test('a lazy module that fails to load falls back at once', async () => {
  const app = await open('/resources/articles/new', { boot: lazyBoot(), define: false })
  const script = app.$(`script[src="${LAZY_URL}"]`)
  assert.ok(script, 'the module was asked for')
  assert.equal(stateOf(app), 'pending')
  script.dispatchEvent(new app.dom.window.Event('error'))
  await tick()
  assert.equal(stateOf(app), 'native', 'before the deadline')
})

test('a kit element whose later render throws declines', async () => {
  const app = await open('/resources/articles/new', { define: false })
  const renders = []
  await withKit(app, (kit) => kit.defineFormElement(TAG, { render(el, update) { renders.push([update.first, [...update.changed]]); if (!update.first) throw new Error('render failed') } }))
  await m32Until(() => stateOf(app) === 'custom')
  assert.equal(stateOf(app), 'custom')
  assert.deepEqual(element(app).form.set('quantity', 3), { ok: true })
  await m32Until(() => stateOf(app) === 'native')
  assert.equal(JSON.stringify(renders), '[[true,["form","host","context"]],[false,["form"]]]')
  assert.equal(stateOf(app), 'native')
  assert.equal(app.fieldInput('quantity').value, '3')
})

const KIT = new URL('../../test-dist/kit/v1/kit.js', import.meta.url)

/** Runs `fn(kit)` with the page's `customElements` as the global one, as a browser module has it. */
async function withKit(app, fn) {
  const kit = await import(KIT.href)
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'customElements')
  globalThis.customElements = app.dom.window.customElements
  try {
    return await fn(kit)
  } finally {
    if (saved) Object.defineProperty(globalThis, 'customElements', saved)
    else delete globalThis.customElements
  }
}

test('a cold create renders at once, asks for the module on mount, shows the placeholder, and becomes the element when it defines', async () => {
  const app = await open('/resources/articles/new', { boot: lazyBoot(), define: false, settle: 0 })
  await m32Until(() => app.fieldInput('title') && app.$(`script[src="${LAZY_URL}"]`))
  assert.ok(app.fieldInput('title'), 'the other fields at once')
  assert.ok(app.$(`script[src="${LAZY_URL}"]`), 'the module is asked for')
  await m32Until(() => app.$('[data-form-element] .skeleton'), 500)
  assert.ok(app.$('[data-form-element] .skeleton'), 'the placeholder after a moment')
  assert.ok(switchButton(app), 'the switch while pending')
  defineForm(app.dom.window)
  app.$(`script[src="${LAZY_URL}"]`).dispatchEvent(new app.dom.window.Event('load'))
  await m32Until(() => stateOf(app) === 'custom')
  assert.equal(stateOf(app), 'custom')
  assert.ok(app.$('[data-form-element] .skeleton') === null)
  const held = await open('/resources/articles/new', { boot: lazyBoot(), define: false, before: (window) => { window.__backroomFormReadyMs = 200 } })
  await sleep(300)
  assert.equal(stateOf(held), 'native', 'held back past the deadline')
  assert.equal(held.calls.filter((call) => call.path.startsWith('/resources/articles/records')).length, 0, 'no record read involved')
})

test('on edit the module is asked for before the record arrives', async () => {
  const api = editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' })
  const app = await open('/resources/articles/records/1/edit', {
    boot: lazyBoot(),
    define: false,
    settle: 50,
    api: (method, path, body) => {
      const reply = api(method, path, body)
      return method === 'GET' && path.startsWith('/resources/articles/records/1') ? { ...reply, delay: 600 } : reply
    },
  })
  assert.ok(app.fieldInput('title') === undefined, 'the record is still on its way')
  assert.ok(app.$(`script[src="${LAZY_URL}"]`), 'the module loads alongside')
})

const SHEET = '/vendor/backroom/ext/main/ext/a.css?id=h1'
/** A window that preloads stylesheets, with a constructable `CSSStyleSheet` stand-in. */
const preloading = (window) => {
  window.__backroomPreloadStylesheets = true
  window.CSSStyleSheet = class {
    replace(text) {
      this.text = text
      return Promise.resolve(this)
    }
  }
}
const withSheets = (api) => (method, path, body) => (path.includes('/ext/main/ext/') ? { body: 'b {}', headers: { 'Content-Type': 'text/css; charset=utf-8' } } : api(method, path, body))
const sheetReads = (app) => app.calls.filter((call) => call.path.includes('/ext/main/ext/a.css')).length

test('one script per module URL, under the page nonce, only for a binding shown in this mode; a lazy-only extension\'s stylesheet waits for it', async () => {
  const two = pricing({ panels: [panel('Basics', { form_element: TAG }), panel('Pricing', { form_element: TAG })] })
  const app = await open('/resources/articles/new', {
    schema: two,
    boot: lazyBoot(),
    define: false,
    before: (window) => {
      const nonced = window.document.createElement('script')
      nonced.setAttribute('nonce', 'n0nce')
      window.document.head.append(nonced)
    },
  })
  const scripts = app.$$('script[src]')
  assert.equal(scripts.length, 1, 'two bindings, one script')
  assert.equal(scripts[0].getAttribute('src'), LAZY_URL)
  assert.equal(scripts[0].type, 'module')
  assert.equal(scripts[0].nonce, 'n0nce', 'the page nonce')
  assert.equal(app.$$('[data-form-element]').length, 2)
  // No binding, or none shown in this mode: no script.
  const plain = await open('/resources/articles/new', { schema: pricing({ panels: [panel('Basics'), panel('Pricing')] }), boot: lazyBoot(), define: false })
  assert.equal(plain.$$('script[src]').length, 0, 'no binding')
  const fields = pricingFields().map((one) => (one['x-admin'].panel === 'Pricing' ? { ...one, 'x-admin': { ...one['x-admin'], hide_on_create: true } } : one))
  const hidden = await open('/resources/articles/new', { schema: pricing({ fields }), boot: lazyBoot(), define: false })
  assert.equal(hidden.$$('script[src]').length, 0, 'no member on create')
  // A lazy-only extension's stylesheet waits for a binding; one with an eager setup entry preloads it.
  const lazyOnly = lazyBoot({ lazy_only: true, stylesheets: [SHEET] })
  const idle = await open('/resources/articles/new', { schema: pricing({ panels: [panel('Basics'), panel('Pricing')] }), boot: lazyOnly, define: false, before: preloading, api: withSheets(createApi()) })
  await sleep(100)
  assert.equal(sheetReads(idle), 0, 'not fetched without a binding')
  const needed = await open('/resources/articles/new', { boot: lazyOnly, define: false, before: preloading, api: withSheets(createApi()) })
  await sleep(100)
  assert.equal(sheetReads(needed), 1, 'fetched for the binding')
  const setup = await open('/resources/articles/new', { schema: pricing({ panels: [panel('Basics'), panel('Pricing')] }), boot: lazyBoot({ stylesheets: [SHEET] }), define: false, before: preloading, api: withSheets(createApi()) })
  await sleep(100)
  assert.equal(sheetReads(setup), 1, 'an eager entry preloads at boot, even when every tag is lazy')
})

/** An element that keeps a light-DOM input, focuses it on `focusField` and answers `answer`. */
const focusable = (answer = true, calls = []) => ({
  connect(el) {
    if (!el.querySelector('input')) el.append(el.ownerDocument.createElement('input'))
  },
  focus(el, name, path) {
    calls.push([name, [...path]])
    el.querySelector('input').focus()
    return answer
  },
})

test('falling back mid-edit keeps every other control as it is, and moves focus only from inside the group', async () => {
  const fields = [...pricingFields(), field('meta', { type: 'object' }, { raw_json: true, panel: 'Basics' })]
  const app = await open('/resources/articles/new', { schema: pricing({ fields }), hooks: focusable() })
  await app.type(app.fieldInput('title'), 'Draft')
  await app.type(app.fieldInput('meta'), '{ not json')
  const [title, meta] = [app.fieldInput('title'), app.fieldInput('meta')]
  element(app).form.set('quantity', 3)
  element(app).querySelector('input').focus()
  element(app).form.decline('gone')
  await tick()
  assert.equal(stateOf(app), 'native')
  assert.ok(app.fieldInput('title') === title && app.fieldInput('meta') === meta, 'no other control remounted')
  assert.equal(meta.value, '{ not json')
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('quantity'), 'focus moves to the first member')
  const unload = new app.dom.window.Event('beforeunload', { cancelable: true })
  app.dom.window.dispatchEvent(unload)
  assert.equal(unload.defaultPrevented, true, 'the unsaved guard still asks')
  // Focus on the switch moves to the first member too; focus outside the group stays.
  const switched = await open('/resources/articles/new')
  switchButton(switched).focus()
  await switched.click(switchButton(switched))
  assert.ok(switched.dom.window.document.activeElement === switched.fieldInput('quantity'))
  const outside = await open('/resources/articles/new')
  outside.fieldInput('title').focus()
  element(outside).form.decline('gone')
  await tick()
  assert.ok(outside.dom.window.document.activeElement === outside.fieldInput('title'), 'focus outside the group stays')
})

/** An inline editor for the article's `lines` (SKU and Quantity), in "Basics". */
const linesField = () => field('lines', {
  title: 'Lines',
  type: 'object',
  additionalProperties: false,
  required: ['rows'],
  properties: {
    version: { type: 'string' },
    rows: {
      type: 'array',
      maxItems: 50,
      items: {
        type: 'object',
        additionalProperties: false,
        properties: {
          id: { type: 'integer' },
          sku: field('sku', { title: 'SKU', type: 'string' }),
          quantity: field('quantity', { title: 'Quantity', type: 'integer', default: 1 }),
        },
      },
    },
  },
}, { kind: 'inline_related', panel: 'Basics', inline: { resource: 'lines', key: 'id', foreign_key: 'article_id', order_by: 'position', max_items: 50, can_create: true, can_update: true, can_delete: true, reorderable: false } })

test('an inline editor row beside the binding keeps its node and its text through a fallback, and is sent', async () => {
  const app = await open('/resources/articles/new', {
    schema: pricing({ fields: [...pricingFields(), linesField()] }),
    api: createApi(() => ({ status: 201, body: written({ id: 7, title: 'Draft' }) })),
  })
  const rows = () => [...group(app, 'lines').querySelectorAll('fieldset[data-path]')]
  await app.click([...group(app, 'lines').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Add row'))
  const sku = rows()[0].querySelector('[data-path=sku] input')
  await app.type(sku, 'D')
  element(app).form.set('quantity', 3)
  element(app).form.set('price', '1.00')
  element(app).form.decline('gone')
  await tick()
  assert.equal(stateOf(app), 'native')
  assert.equal(rows().length, 1)
  assert.ok(rows()[0].querySelector('[data-path=sku] input') === sku, 'the row\'s input is the same node')
  assert.equal(sku.value, 'D')
  await app.type(app.fieldInput('title'), 'Draft')
  await app.submit()
  await sleep(100)
  assert.equal(app.raws.at(-1), '{"title":"Draft","quantity":3,"price":"1.00","lines":{"rows":[{"quantity":1,"sku":"D"}]}}')
})

test('focus inside the element moves to the first member with a problem', async () => {
  const app = await open('/resources/articles/records/1/edit', {
    hooks: focusable(false),
    api: editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }, () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { stock: ['Too few.'] } } } })),
  })
  element(app).form.set('stock', 1)
  await app.submit()
  await sleep(150)
  element(app).querySelector('input').focus()
  element(app).form.decline('gone')
  await tick()
  assert.ok(app.dom.window.document.activeElement === app.fieldInput('stock'))
  await tabTo(app, app.fieldInput('stock'))
})

/** Pricing on its own tab, in a collapsible panel that starts closed. */
const tabbedPricing = () => {
  const fields = pricingFields().map((one) => (one['x-admin'].panel === 'Pricing' ? { ...one, 'x-admin': { ...one['x-admin'], tab: 'more' } } : one))
  const schema = pricing({ fields, panels: [panel('Basics', { tab: 'main' }), panel('Pricing', { tab: 'more', collapsed: true, form_element: TAG })] })
  schema.resources[0].layout.tabs = [{ key: 'main', label: 'Main' }, { key: 'more', label: 'More' }]
  return schema
}
const rejectQuantity = () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { quantity: ['Too many.'] } } } })

test('a server error on a member opens its tab and panel and asks the element to focus it; the summary, badge and problems line count it', async () => {
  const calls = []
  const app = await open('/resources/articles/records/1/edit', { schema: tabbedPricing(), hooks: focusable(true, calls), api: editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }, rejectQuantity) })
  assert.ok(!container(app).closest('details').open, 'a closed panel')
  element(app).form.set('quantity', 9)
  await app.submit()
  await sleep(200)
  assert.deepEqual(calls, [['quantity', []]], 'the element was asked')
  assert.match(app.$('[role=tab][aria-selected=true]').textContent, /^More/, 'its tab')
  assert.ok(container(app).closest('details').open, 'the panel opened')
  assert.ok(element(app).contains(app.dom.window.document.activeElement), 'focus is in the element')
  assert.match(app.$('[data-error-summary]').textContent, /quantity/)
  assert.match(app.$$('[role=tab]').find((tab) => tab.textContent.startsWith('More')).textContent, /1/)
  const line = container(app).querySelector('[data-form-problems]')
  assert.match(line.textContent, /Problems:\s*quantity/)
  await app.click(line.querySelector('button'))
  assert.equal(calls.length, 2, 'the line focuses through the element too')
  // The switch sits outside the summary: clicking it doesn't close the panel.
  const details = container(app).closest('details')
  await app.click(switchButton(app))
  assert.ok(details.open, 'the panel stays open')
})

test('an element that can\'t focus a member hands focus to its group with a notice; a pending group takes it', async () => {
  const app = await open('/resources/articles/records/1/edit', { hooks: focusable(false), api: editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }, rejectQuantity) })
  element(app).form.set('quantity', 9)
  await app.submit()
  await sleep(200)
  assert.ok(app.dom.window.document.activeElement === container(app), 'the group')
  assert.match(container(app).textContent, /This section can’t move to quantity here\./)
  assert.ok(switchButton(app), 'beside the switch')
  // A save that stops on a pending binding's member focuses its group.
  const pending = await open('/resources/articles/new', { hooks: { ready: false }, before: (window) => { window.__backroomFormReadyMs = 60_000 } })
  pending.dom.window.dispatchEvent(new pending.dom.window.KeyboardEvent('keydown', { key: 's', metaKey: true, bubbles: true, cancelable: true }))
  await sleep(150)
  assert.equal(pending.writes().length, 0)
  assert.ok(pending.dom.window.document.activeElement === container(pending), 'the pending group')
})

test('a form without a bound panel costs nothing: no script, mount, timer or subscription', async () => {
  const plain = pricing({ panels: [panel('Basics'), panel('Pricing')] })
  const timers = []
  const set = globalThis.setTimeout
  globalThis.setTimeout = (fn, ms, ...rest) => {
    timers.push(ms)
    return set(fn, ms, ...rest)
  }
  let stats
  try {
    const app = await open('/resources/articles/new', { schema: plain, boot: lazyBoot(), define: false })
    stats = app.dom.window.__backroomExtensions.stats()
    assert.equal(app.$$('script[src]').length, 0)
    assert.ok(container(app) === null)
  } finally {
    globalThis.setTimeout = set
  }
  assert.equal(timers.filter((ms) => ms === 3000).length, 0, 'no readiness deadline')
  const bare = await open('/resources/articles/new', { schema: plain, boot: {}, define: false })
  assert.deepEqual(stats, bare.dom.window.__backroomExtensions.stats(), 'the same as without extensions')
})

test('a save retires the element\'s form', async () => {
  const app = await open('/resources/articles/records/1/edit')
  const beforeSave = element(app).form
  assert.deepEqual(beforeSave.set('quantity', 7), { ok: true })
  await tick()
  await app.submit()
  await sleep(200)
  assert.equal(app.raws.at(-1), '{"quantity":7}')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1', 'the record page')
  assert.deepEqual(beforeSave.set('quantity', 1), { ok: false, code: 'stale' })
  assert.deepEqual(await beforeSave.options('currency', ''), { ok: false, code: 'stale' })
  assert.equal(app.writes().length, 1)
})

test('Reload, a save and a new generation retire the element\'s form; a duplicate starts dirty and its choice is cleared with its source', async () => {
  let patches = 0
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' }
  const app = await open('/resources/articles/records/1/edit', {
    api: editApi(row, (method, body) => {
      patches += 1
      return patches === 1 ? { status: 409, body: { error: { code: 'record_changed', message: 'changed' } } } : { body: written({ ...row, ...body }) }
    }),
  })
  const old = element(app)
  const before = old.form
  before.set('quantity', 9)
  await app.submit()
  await sleep(150)
  await app.click(app.button('Reload'))
  assert.ok(element(app) !== old, 'a new instance')
  assert.deepEqual(before.set('quantity', 8), { ok: false, code: 'stale' })
  assert.deepEqual(element(app).form.set('quantity', 7), { ok: true })
  await tick()
  const beforeSave = element(app).form
  await app.submit()
  await sleep(200)
  assert.equal(app.raws.at(-1), '{"quantity":7}')
  assert.deepEqual(beforeSave.set('quantity', 1), { ok: false, code: 'stale' }, 'the save retired it')

  // A duplicate: prefilled members are dirty; the choice belongs to the source.
  const source = (method, path) => {
    if (path === '/resources/articles/records/1/duplicate') return { body: { data: { title: 'A', quantity: 4, price: '1.00' }, labels: {}, title: 'A', omitted: [] } }
    return createApi()(method, path)
  }
  const schema = pricing()
  schema.resources[0].abilities.duplicate = true
  const copy = await open('/resources/articles/new?from=1', { schema, api: source })
  await sleep(100)
  assert.equal(element(copy).form.fields.quantity.value, 4)
  assert.equal(element(copy).form.fields.quantity.dirty, true)
  await copy.click(switchButton(copy))
  assert.equal(stateOf(copy), 'native')
  copy.dom.window.history.pushState({}, '', '/admin/resources/articles/new')
  copy.dom.window.dispatchEvent(new copy.dom.window.PopStateEvent('popstate', { state: copy.dom.window.history.state }))
  await sleep(300)
  assert.equal(stateOf(copy), 'custom', 'a new source: the element again')

  // A new generation on a cold create.
  const cold = await open('/resources/articles/new', { schema: pricing({ fields: deliveryFields() }), api: (method, path, body) => (path === '/denied' ? { status: 403, body: { error: { code: 'forbidden', message: 'No.' } } } : deliveries({ delay: () => 500 })(method, path, body)) })
  await cold.type(cold.fieldInput('title'), 'Mine')
  const first = element(cold).form
  first.set('local', true)
  first.set('country_id', 1)
  const waiting = first.options('city_id', '')
  await cold.dom.window.__backroomCache.load(['denied'], '/denied').catch(() => {})
  assert.deepEqual(await waiting, { ok: false, code: 'stale' })
  assert.deepEqual(first.set('locked', true), { ok: false, code: 'stale' })
  await tick()
  assert.equal(cold.fieldInput('title').value, 'Mine', 'the draft stays')
  assert.equal(element(cold).form.fields.country_id.value, 1)
  assert.deepEqual(element(cold).form.set('locked', true), { ok: true }, 'the new form works')

  // Leaving with the element's edits asks first.
  const leaving = await open('/resources/articles/records/1/edit')
  element(leaving).form.set('quantity', 2)
  await tick()
  await leaving.click(leaving.$$('nav a').find((anchor) => anchor.textContent.trim() === 'Articles'))
  assert.match(leaving.$('[role=dialog]').textContent, /Discard unsaved changes/)
})

test('a save the actor can no longer view leaves for the list and retires the element\'s form', async () => {
  let saved = false
  const record = editApi({ id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR' })
  const app = await open('/resources/articles/records/1/edit', {
    api: (method, path, body) => {
      if (method === 'PATCH') {
        saved = true
        return { body: { saved: true, id: null, data: null } }
      }
      if (saved && path.startsWith('/resources/articles/records/1')) return { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
      return record(method, path, body)
    },
  })
  const form = element(app).form
  assert.deepEqual(form.set('quantity', 9), { ok: true })
  await tick()
  await app.submit()
  await sleep(300)
  assert.equal(app.raws.at(-1), '{"quantity":9}')
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles', 'back to the list')
  assert.match(app.dom.window.document.body.textContent, /Saved\. You can no longer view this record\./)
  assert.ok(element(app) === null, 'the element is gone')
  assert.deepEqual(form.set('quantity', 1), { ok: false, code: 'stale' }, 'its form is retired')
  assert.deepEqual(form.reset('quantity'), { ok: false, code: 'stale' })
  await sleep(100)
  assert.equal(app.writes().length, 1, 'nothing more was sent')
})

test('edits in one tick all apply, in order, to the latest draft', async () => {
  const app = await open('/resources/articles/new')
  const form = element(app).form
  form.set('quantity', 1)
  form.set('stock', 2)
  form.set('price', '3.00')
  await app.submit()
  await sleep(100)
  assert.equal(app.raws.at(-1), '{"quantity":1,"stock":2,"price":"3.00"}', 'every edit, even before a render')
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('currency', { type: 'string', enum: ['EUR', 'USD'] }, { panel: 'Pricing' }),
    field('discount', { type: ['integer', 'null'] }, { panel: 'Pricing', visible_when: { op: 'eq', col: 'currency', val: 'USD' } }),
  ]
  const conditional = await open('/resources/articles/new', { schema: pricing({ fields, panels: [panel('Pricing', { form_element: TAG })] }) })
  const shown = element(conditional).form
  assert.deepEqual([shown.set('currency', 'USD'), shown.set('discount', 5)], [{ ok: true }, { ok: true }], 'shown by the first edit')
  assert.deepEqual([shown.set('currency', 'EUR'), shown.set('discount', 6)], [{ ok: true }, { ok: false, code: 'unavailable' }], 'hidden by the first edit')
})

test('the group spans the panel\'s grid; after the switch the standard fields are the grid\'s own cells', async () => {
  const app = await open('/resources/articles/new')
  const box = container(app)
  assert.match(box.className, /col-span-full/)
  const grid = box.parentElement
  await app.click(switchButton(app))
  assert.ok(group(app, 'quantity').parentElement === grid, 'direct children of the grid')
  const bound = [group(app, 'quantity').className, grid.className, grid.children.length]
  const unbound = await open('/resources/articles/new', { schema: pricing({ panels: [panel('Basics'), panel('Pricing')] }), define: false })
  const cell = group(unbound, 'quantity')
  assert.deepEqual(bound, [cell.className, cell.parentElement.className, cell.parentElement.children.length], 'as in an unbound panel')
})

const STYLED = { extensions: [{ id: 'ext', elements: [TAG], stylesheets: [SHEET] }] }

test('a kit element becomes the editor only once its linked stylesheet settles, or falls back at the deadline', async () => {
  for (const manual of [false, true]) {
    const app = await open('/resources/articles/new', { boot: STYLED, define: false })
    await withKit(app, (kit) => kit.defineFormElement(TAG, manual ? { ready: 'manual', render(el, update) { if (update.first) el.form.ready() } } : { render() {} }))
    await m32Until(() => element(app)?.shadowRoot?.querySelector('link'))
    const link = element(app).shadowRoot.querySelector('link')
    assert.equal(link.getAttribute('href'), SHEET)
    await sleep(100)
    assert.equal(stateOf(app), 'pending', `${manual ? 'manual' : 'automatic'}: rendered, styles pending`)
    assert.deepEqual(element(app).form.set('quantity', 1), { ok: false, code: 'busy' })
    link.dispatchEvent(new app.dom.window.Event('load'))
    await m32Until(() => stateOf(app) === 'custom')
    assert.equal(stateOf(app), 'custom')
    assert.deepEqual(element(app).form.set('quantity', 1), { ok: true })
  }
  const late = await open('/resources/articles/new', { boot: STYLED, define: false, before: (window) => { window.__backroomFormReadyMs = 400 } })
  await withKit(late, (kit) => kit.defineFormElement(TAG, { render() {} }))
  await sleep(600)
  assert.equal(stateOf(late), 'native', 'the sheet held past the deadline')
})

/**
 * A window with constructable, adoptable sheets, the path a browser takes. jsdom has neither, so
 * `CSSStyleSheet` and `ShadowRoot.adoptedStyleSheets` are stubs: the sheet keeps its text.
 */
const adoptable = (window) => {
  window.__backroomPreloadStylesheets = true
  window.CSSStyleSheet = class {
    replace(text) {
      this.text = text
      return Promise.resolve(this)
    }
    replaceSync(text) {
      this.text = text
    }
  }
  Object.defineProperty(window.ShadowRoot.prototype, 'adoptedStyleSheets', {
    configurable: true,
    get() { return this.sheets ?? [] },
    set(list) { this.sheets = list },
  })
}
const servedSheet = (type, delay = 0) => (method, path, body) => (path.includes('/ext/main/ext/') ? { body: 'b {}', headers: { 'Content-Type': type }, delay } : createApi()(method, path, body))

test('with constructable sheets a kit element adopts the preloaded sheet and is ready after its first render; a sheet it can\'t adopt is linked and waited for', async () => {
  const app = await open('/resources/articles/new', { boot: STYLED, define: false, before: adoptable, api: servedSheet('text/css; charset=utf-8', 400) })
  await withKit(app, (kit) => kit.defineFormElement(TAG, { render() {} }))
  await sleep(100)
  assert.equal(stateOf(app), 'pending', 'the binding waits for the preload')
  assert.ok(element(app) === null, 'nothing mounted yet')
  await m32Until(() => stateOf(app) === 'custom', 1000)
  assert.equal(stateOf(app), 'custom', 'ready without a load event')
  const root = element(app).shadowRoot
  assert.ok(root.querySelector('link') === null, 'nothing linked')
  assert.ok(root.adoptedStyleSheets.some((sheet) => sheet.text === 'b {}'), 'the preloaded sheet is adopted')
  assert.deepEqual(element(app).form.set('quantity', 1), { ok: true })
  // A sheet the preload can't prepare (not served as CSS): the kit links it and waits for it.
  const linked = await open('/resources/articles/new', { boot: STYLED, define: false, before: adoptable, api: servedSheet('text/plain') })
  await withKit(linked, (kit) => kit.defineFormElement(TAG, { render() {} }))
  await m32Until(() => element(linked)?.shadowRoot?.querySelector('link'))
  const link = element(linked).shadowRoot.querySelector('link')
  assert.equal(link.getAttribute('href'), SHEET)
  await sleep(100)
  assert.equal(stateOf(linked), 'pending', 'rendered, the linked sheet pending')
  assert.deepEqual(element(linked).form.set('quantity', 1), { ok: false, code: 'busy' })
  link.dispatchEvent(new linked.dom.window.Event('load'))
  await m32Until(() => stateOf(linked) === 'custom')
  assert.equal(stateOf(linked), 'custom')
})

const DEMO_TAG = 'demo-pricing'
const DEMO_URL = '/vendor/backroom/ext/main/demo/pricing.js?id=h3'
const PRICING_MODULE = new URL('../../../examples/demo-app/extensions/demo/pricing.js', import.meta.url)
let kitMapped = false
let pricingLoads = 0

/** Runs the demo's `pricing.js` in `app`'s window, on this build's kit (a fresh copy per window). */
async function loadDemoPricing(app) {
  if (!kitMapped) {
    const { registerHooks } = await import('node:module')
    registerHooks({ resolve: (specifier, context, next) => (specifier === '/vendor/backroom/kit/v1/kit.js' ? { url: KIT.href, shortCircuit: true } : next(specifier, context)) })
    kitMapped = true
  }
  await withKit(app, () => import(`${PRICING_MODULE.href}?window=${++pricingLoads}`))
  app.$(`script[src="${DEMO_URL}"]`).dispatchEvent(new app.dom.window.Event('load'))
  await m32Until(() => stateOf(app) === 'custom')
}

/** The products' "Basics" (a name and an uploaded image) and "Pricing", bound to the demo's element. */
function demoProducts({ writable = true } = {}) {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { panel: 'Basics' }),
    field('image', { type: ['object', 'null'] }, { ...m17FileHints, panel: 'Basics' }),
    field('price', { type: 'string', format: 'decimal' }, { panel: 'Pricing', kind: 'decimal', required: true, writable_on_update: writable }),
    field('sale_price', { type: ['string', 'null'], format: 'decimal' }, { panel: 'Pricing', kind: 'decimal', writable_on_update: writable }),
  ]
  return pricing({ fields, panels: [panel('Basics'), panel('Pricing', { form_element: DEMO_TAG })] })
}
const DEMO_BOOT = { extensions: [{ id: 'demo', elements: [DEMO_TAG], stylesheets: [], lazy: [{ url: DEMO_URL, elements: [DEMO_TAG] }] }] }
const shadowInputs = (app) => [...app.$(DEMO_TAG).shadowRoot.querySelectorAll('input')]
async function typeShadow(app, input, text) {
  input.value = text
  input.dispatchEvent(new app.dom.window.Event('input', { bubbles: true, composed: true }))
  await tick()
}

test('the demo\'s discount is worked out in exact cents, a half cent rounding away from zero', async () => {
  const app = await mount('/resources/articles/new', demoProducts(), createApi(), { bootstrap: DEMO_BOOT })
  await loadDemoPricing(app)
  const [price, percent] = shadowInputs(app)
  const cases = [
    ['1.15', '50', '0.58'],
    ['0.05', '50', '0.03'],
    ['2.50', '33.3', '1.67'],
    ['0.01', '150', '-0.01'],
    ['99.00', '10', '89.10'],
    ['90071992547409.93', '10', '81064793292668.94'],
  ]
  for (const [base, off, expected] of cases) {
    await typeShadow(app, price, base)
    await typeShadow(app, percent, off)
    assert.equal(app.$(DEMO_TAG).form.fields.sale_price.value, expected, `${base} less ${off} %`)
  }
})

test('the demo\'s pricing element works out the sale price, shows the server\'s error, is read-only without write access, and the upload beside it survives a fallback', async () => {
  // A cold create: the percentage gives the sale price.
  const created = await mount('/resources/articles/new', demoProducts(), createApi(), { bootstrap: DEMO_BOOT })
  await loadDemoPricing(created)
  const [price, percent, sale] = shadowInputs(created)
  assert.ok(percent.disabled, 'no percentage without a price')
  await typeShadow(created, price, '99.00')
  assert.ok(!percent.disabled)
  await typeShadow(created, percent, '10')
  assert.equal(created.$(DEMO_TAG).form.fields.sale_price.value, '89.10')
  assert.equal(sale.value, '89.10')
  await created.type(created.fieldInput('name'), 'Tote')
  await created.submit()
  await sleep(100)
  assert.equal(created.raws.at(-1), '{"name":"Tote","price":"99.00","sale_price":"89.10"}')

  // An edit: the server's 422 on the sale price shows in the element, which takes focus.
  const row = { id: 1, name: 'Tote', image: null, price: '99.00', sale_price: null }
  const edited = await mount('/resources/articles/records/1/edit', demoProducts(), editApi(row, () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { sale_price: ['The sale price must be at least 0.'] } } } })), { bootstrap: DEMO_BOOT })
  await loadDemoPricing(edited)
  const [, , saleInput] = shadowInputs(edited)
  await typeShadow(edited, saleInput, '-1')
  await edited.submit()
  await sleep(200)
  const root = edited.$(DEMO_TAG).shadowRoot
  assert.match(root.textContent, /The sale price must be at least 0\./)
  assert.ok(root.activeElement === saleInput, 'focus is on the sale price')
  assert.equal(saleInput.getAttribute('aria-invalid'), 'true')
  assert.match(container(edited).querySelector('[data-form-problems]').textContent, /sale_price/)

  // Without write access both prices are read-only.
  const viewer = await mount('/resources/articles/records/1/edit', demoProducts({ writable: false }), editApi(row), { bootstrap: DEMO_BOOT })
  await loadDemoPricing(viewer)
  assert.ok(shadowInputs(viewer).every((input) => input.disabled), 'every input is read-only')
  assert.equal(shadowInputs(viewer)[0].value, '99.00')

  // An upload in "Basics" goes on while the pricing group falls back, and is saved.
  const uploads = m29Uploads()
  const uploading = await mount('/resources/articles/new', demoProducts(), (method, path, body) => {
    const uploaded = uploads(method, path)
    if (uploaded) return { ...uploaded, delay: 300 }
    return createApi()(method, path, body)
  }, { bootstrap: DEMO_BOOT })
  await loadDemoPricing(uploading)
  await typeShadow(uploading, shadowInputs(uploading)[0], '12.00')
  await m17Choose(uploading, 'mug.png')
  const chooser = uploading.$('[data-file-input] input[type=file]')
  await uploading.click(switchButton(uploading))
  assert.equal(stateOf(uploading), 'native')
  assert.ok(uploading.$('[data-file-input] input[type=file]') === chooser, 'the upload\'s control stayed')
  await sleep(400)
  await uploading.type(uploading.fieldInput('name'), 'Mug')
  await uploading.submit()
  await sleep(100)
  assert.equal(uploading.writes().filter((call) => call.path === '/resources/articles').length, 1)
  assert.match(uploading.raws.at(-1), /"image":\{"upload":"upl_1"\}/)
  assert.match(uploading.raws.at(-1), /"price":"12\.00"/)
})

// --- Exact integers beyond 2^53 in the manifest and in labels --------------------------------------

/** A safe stand-in the tests write, swapped for `BIG` in the text the server sends. */
const STAND_IN = 9007199254740000
const BIG = '9007199254740993'
const exactText = (value) => JSON.stringify(value).replaceAll(String(STAND_IN), BIG)
const titled = (extra = {}) => ({ type: 'integer', enum: [1, STAND_IN], oneOf: [{ const: 1, title: 'Low', ...extra }, { const: STAND_IN, title: 'Huge', ...(extra.description ? { description: 'Very high.' } : {}) }] })

test('titled integer choices beyond 2^53 keep their titles in the select, the list, an action\'s radios and choiceLabel', async () => {
  const schema = pricing({ fields: [...pricingFields(), field('level', titled(), { panel: 'Basics', show_in_list: true, kind: 'enum' }), field('grade', titled(), { panel: 'Pricing' })] })
  schema.resources[0].actions = [actionEntry({ name: 'rank', label: 'Rank', side_effect: 'read_only', target: 'standalone', placement: ['index'], input_schema: { type: 'object', properties: { tier: { title: 'Tier', ...titled({ description: 'Ordinary.' }) } }, required: ['tier'] } })]
  const app = await mount('/resources/articles/new', () => ({ __reply: { status: 200, body: exactText(schema) } }), createApi(), { bootstrap: EAGER, before: (window) => defineForm(window) })
  assert.deepEqual([...app.fieldInput('level').options].map((option) => option.textContent).slice(1), ['Low', 'Huge'], 'the native select')
  assert.deepEqual(element(app).form.set('grade', BigInt(BIG)), { ok: true })
  await tick()
  assert.equal(element(app).form.fields.grade.choiceLabel, 'Huge', 'the element\'s choice label')
  // The list's column and a standalone action's described radios.
  const list = await mount('/resources/articles', () => ({ __reply: { status: 200, body: exactText(schema) } }), (method, path) => {
    if (shellRead(method, path)) return incidental(method, path)
    if (method === 'GET' && path.startsWith('/resources/articles?')) return { body: exactText(page([{ id: 1, title: 'A', quantity: 1, stock: 1, price: '1.00', currency: 'EUR', level: STAND_IN, grade: 1 }]).body) }
    return incidental(method, path)
  }, { bootstrap: EAGER })
  assert.match(list.$('table tbody').textContent, /Huge/, 'the list cell')
  assert.doesNotMatch(list.$('table tbody').textContent, /9007199254740993/)
  await list.click(list.$('main button[aria-label="More"]'))
  list.$$('[role=menuitem]').find((item) => item.textContent === 'Rank').click()
  await sleep(30)
  const radios = list.$('[role=dialog] [role=radiogroup][data-described-options]')
  assert.match(radios.textContent, /Low.*Ordinary\..*Huge.*Very high\./s, 'the described radios')
})

test('in another language an exact integer bound stays exact', async () => {
  const fields = [...pricingFields(), field('serial', { type: 'integer', minimum: 0, maximum: STAND_IN }, { panel: 'Basics' })]
  const schema = pricing({ fields, panels: [panel('Basics'), panel('Pricing')] })
  const catalog = { locale: 'ru', name: 'Русский', strings: {}, app: { Basics: 'Основное' } }
  const app = await mount('/resources/articles/new', () => ({ __reply: { status: 200, body: exactText(schema) } }), (method, path, body) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : createApi()(method, path, body)), { bootstrap: ruBootstrap })
  await m32Until(() => app.fieldInput('serial'))
  assert.equal(app.fieldInput('serial').getAttribute('max'), BIG, 'its digits, not an object')
})

/** Runs `fn` on a runtime whose `JSON.parse` still gives a reviver the source text, but without `JSON.rawJSON`. */
async function withoutRawJsonOnly(fn) {
  const raw = Object.getOwnPropertyDescriptor(JSON, 'rawJSON')
  Reflect.deleteProperty(JSON, 'rawJSON')
  try {
    return await fn()
  } finally {
    if (raw) Object.defineProperty(JSON, 'rawJSON', raw)
  }
}

test('a relation\'s label beyond 2^53 is found by its digits on a runtime without JSON.rawJSON', async () => {
  const fields = [...pricingFields(), field('owner_id', { type: ['integer', 'null'] }, { panel: 'Pricing', kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'articles', display_field: 'title' } })]
  const row = { id: 1, title: 'A', quantity: 4, stock: 5, price: '1.00', currency: 'EUR', owner_id: STAND_IN }
  const reply = exactText(record(row, { labels: { owner_id: { [STAND_IN]: 'Big owner' } } }))
  await withoutRawJsonOnly(async () => {
    const app = await open('/resources/articles/records/1/edit', {
      schema: pricing({ fields }),
      api: (method, path, body) => (method === 'GET' && path.startsWith('/resources/articles/records/1') ? { body: reply } : editApi(row)(method, path, body)),
    })
    assert.equal(element(app).form.fields.owner_id.value.digits, BIG, 'read exactly')
    assert.equal(element(app).form.fields.owner_id.choiceLabel, 'Big owner')
  })
})

test('a toggle stamp\'s draft stops the save, shows as text after the switch, and commits once it parses', async () => {
  const fields = [...pricingFields(), field('featured_since', { type: ['string', 'null'], format: 'date-time', title: 'Featured' }, { panel: 'Pricing', toggle: true })]
  const app = await open('/resources/articles/new', { schema: pricing({ fields }) })
  const form = element(app).form
  assert.deepEqual(form.set('price', '1.00'), { ok: true })
  assert.deepEqual(form.setDraft('featured_since', 'not-a-date'), { ok: true })
  await tick()
  assert.equal(element(app).form.fields.featured_since.draft, 'not-a-date')
  await app.submit()
  await sleep(100)
  assert.equal(app.writes().length, 0, 'Save stops')
  assert.match(app.$('[data-error-summary]').textContent, /Featured/)
  await app.click(switchButton(app))
  const input = group(app, 'featured_since').querySelector('input')
  assert.equal(input.getAttribute('role'), null, 'a text input, not the switch')
  assert.equal(input.value, 'not-a-date', 'the draft is shown')
  await app.type(input, '2026-12-03T10:00:00Z')
  input.dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  await tick()
  assert.ok(group(app, 'featured_since').querySelector('[role=switch]'), 'the switch again')
  await app.submit()
  await sleep(100)
  assert.equal(app.raws.at(-1), '{"price":"1.00","featured_since":"2026-12-03T10:00:00Z"}')
})

test('a provider search that matches nothing still fills the list that names the value', async () => {
  const app = await open('/resources/articles/records/4/edit', { schema: pricing({ fields: deliveryFields() }), api: deliveries() })
  assert.equal(element(app).form.fields.warehouse.choiceLabel, null, 'a cold list')
  assert.deepEqual(await element(app).form.options('warehouse', 'zzz'), { ok: true, choices: [] })
  await tick()
  assert.equal(element(app).form.fields.warehouse.choiceLabel, 'North hub')
  // Text that isn't a string (plain JavaScript) is refused, not thrown.
  const odd = element(app).form.options('warehouse', undefined)
  assert.deepEqual(await Promise.race([odd, sleep(300).then(() => 'never answered')]), { ok: false, code: 'invalid_value' })
})

test('the placeholder lies over the pending element\'s box, which keeps its place', async () => {
  const app = await open('/resources/articles/new', { hooks: { ready: false }, before: (window) => { window.__backroomFormReadyMs = 60_000 } })
  await m32Until(() => container(app).querySelector('.skeleton'), 1000)
  const skeleton = container(app).querySelector('.skeleton')
  const body = skeleton.parentElement
  assert.ok(body.matches('[data-form-body]'), 'beside the element, in one box')
  assert.match(body.className, /\brelative\b/)
  assert.match(body.className, /\bmin-h-24\b/, 'a height while the element\'s box may be empty')
  assert.match(skeleton.className, /\babsolute\b/)
  assert.match(skeleton.className, /\binset-0\b/)
  const wrapper = [...body.children].find((child) => child.contains(element(app)))
  assert.ok(wrapper, 'the element\'s wrapper under the placeholder')
  assert.match(wrapper.className, /\binvisible\b/, 'hidden, its box kept')
  assert.ok([...body.children].indexOf(skeleton) > [...body.children].indexOf(wrapper), 'painted over it')
  element(app).form.ready()
  await tick()
  assert.ok(container(app).querySelector('.skeleton') === null)
  assert.doesNotMatch(body.className, /min-h-24/)
  assert.ok(wrapper.contains(element(app)) && wrapper.parentElement === body, 'the same wrapper')
})

test('a form element on an untitled group sits in the group\'s grid and is named by its members', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { type: 'string' }, { panel: 'Basics' }),
    field('cutoff', { type: ['string', 'null'] }, { panel: 'restock' }),
    field('next_at', { type: ['string', 'null'], title: 'Next at' }, { panel: 'restock' }),
  ]
  const app = await open('/resources/articles/new', { schema: pricing({ fields, panels: [panel('Basics'), panel('restock', { group: true, form_element: TAG })] }) })
  const box = container(app, 'restock')
  assert.ok(app.$('[data-group="restock"]').contains(box), 'in the group\'s grid')
  assert.deepEqual(Object.keys(element(app).form.fields), ['cutoff', 'next_at'])
  assert.equal(box.querySelector('.sr-only').textContent, 'cutoff, Next at', 'its members\' labels')
  assert.match(switchButton(app, 'restock').getAttribute('aria-label'), /cutoff, Next at/)
  await app.click(switchButton(app, 'restock'))
  assert.ok(app.fieldInput('cutoff') && app.$('[data-group="restock"]').contains(app.fieldInput('cutoff')), 'the standard fields in the grid')
})

test('the element keeps its node when a condition empties and refills a sibling stack in its row', async () => {
  const place = (stack) => ({ tab: null, row: { key: 'r', stack, weight: 1 } })
  const fields = [
    ...pricingFields(),
    field('enabled', { type: 'boolean' }, { panel: 'Basics' }),
    field('note', { type: ['string', 'null'] }, { panel: 'Side', visible_when: { op: 'eq', col: 'enabled', val: true } }),
  ]
  const panels = [panel('Basics'), panel('Pricing', { form_element: TAG, ...place(0) }), panel('Side', place(1))]
  const app = await open('/resources/articles/new', { schema: pricing({ fields, panels }) })
  const el = element(app)
  assert.ok(app.fieldInput('note') === undefined, 'the sibling stack starts empty')
  el.form.set('quantity', 3)
  await app.click(app.fieldInput('enabled'))
  assert.ok(app.fieldInput('note'), 'the sibling stack fills')
  assert.ok(element(app) === el, 'the same element')
  await app.click(app.fieldInput('enabled'))
  assert.ok(app.fieldInput('note') === undefined)
  assert.ok(element(app) === el, 'still the same element')
  assert.deepEqual(el.form.set('quantity', 4), { ok: true }, 'its form still works')
})

test('an element that declines while it connects stays retired', async () => {
  let captured
  const app = await open('/resources/articles/records/4/edit', {
    schema: pricing({ fields: deliveryFields() }),
    api: deliveries(),
    hooks: {
      ready: false,
      connect(el) {
        captured = el.form
        el.form.decline('not today')
      },
    },
  })
  await tick()
  assert.equal(stateOf(app), 'native')
  assert.deepEqual(captured.set('country_id', 2), { ok: false, code: 'stale' })
  const reads = optionReads(app, 'warehouse').length
  assert.deepEqual(await captured.options('warehouse', ''), { ok: false, code: 'stale' })
  assert.equal(optionReads(app, 'warehouse').length, reads, 'no request')
})

const KIT_TESTING = new URL('../../test-dist/kit/v1/testing.js', import.meta.url)
/** A `fakeForm` over the real form's snapshot: the same members, values, schemas and writability. */
const fakeOf = (testing, form, mode) =>
  testing.fakeForm(Object.fromEntries(Object.entries(form.fields).map(([name, entry]) => [name, { ...('value' in entry ? { value: entry.value } : {}), schema: entry.schema, writable: entry.writable }])), { mode })

test('fakeForm answers as the real form for a write-purpose picker, a server default and choice reads', async () => {
  const testing = await import(KIT_TESTING.href)
  const app = await open('/resources/articles/records/4/edit', { schema: pricing({ fields: deliveryFields() }), api: deliveries() })
  const real = element(app).form
  const fake = fakeOf(testing, real, 'edit')
  // A picker with a write purpose can't be emptied.
  for (const value of [null, undefined]) assert.deepEqual(fake.set('city_id', value), real.set('city_id', value), `city_id ← ${value}`)
  assert.deepEqual(real.set('city_id', null), { ok: false, code: 'invalid_value' })
  // Only relations and provider fields have choices to read.
  for (const name of ['local', 'warehouse', 'country_id']) {
    const [mine, theirs] = [await fake.options(name, ''), await real.options(name, '')]
    assert.deepEqual([mine.ok, mine.code], [theirs.ok, theirs.code], name)
  }
  assert.equal((await fake.options('local', '')).code, 'invalid_value')
  // On create, a relation the server fills in is left out when emptied, not set to null.
  const relation = { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'articles', display_field: 'title' } }
  const fields = [...pricingFields(), field('owner_id', { type: ['integer', 'null'] }, { panel: 'Pricing', ...relation, server_value: 'default_actor_key' })]
  const created = await open('/resources/articles/new', { schema: pricing({ fields }) })
  const form = element(created).form
  const blank = fakeOf(testing, form, 'create')
  for (const value of [2, undefined]) assert.deepEqual(blank.set('owner_id', value), form.set('owner_id', value))
  await tick()
  assert.equal('value' in element(created).form.fields.owner_id, false, 'the real form leaves it out')
  assert.equal('value' in blank.fields.owner_id, false, 'and so does the fake')
})

test('demo-pricing flags a decimal comma in % off and blocks save, and clearing % off clears sale_price', async () => {
  const app = await mount('/resources/articles/new', demoProducts(), createApi(), { bootstrap: DEMO_BOOT })
  await loadDemoPricing(app)
  const [price, percent, sale] = shadowInputs(app)
  await app.type(app.fieldInput('name'), 'Bowl')
  await typeShadow(app, price, '42.00')
  await typeShadow(app, percent, '12')
  assert.equal(app.$(DEMO_TAG).form.fields.sale_price.value, '36.96')
  // Typing a decimal comma flags % off invalid and prevents silently saving 12%.
  await typeShadow(app, percent, '12,5')
  assert.equal(percent.getAttribute('aria-invalid'), 'true')
  assert.notEqual(percent.validationMessage, '')
  await app.submit()
  await sleep(60)
  assert.equal(app.writes().length, 0, 'invalid % off blocks submission')
  // Clearing % off clears both the error and the discounted sale_price.
  await typeShadow(app, percent, '')
  assert.equal(percent.validationMessage, '')
  assert.equal(sale.value, '')
  assert.equal(app.$(DEMO_TAG).form.fields.sale_price.value, null)
})
