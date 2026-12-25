// SPA tests: a Save that can't go through always says why. jsdom applies the browser's constraint
// checks but has no layout and no `badInput`, so those two need a real browser.
import assert from 'node:assert/strict'
import { incidental, mount, record, sleep, test } from './harness.mjs'
import { field, group, m28bInline, m32Boot, m32Define, M32_FIELD_PROPS, m32Until, manifest, press, written } from './fixtures.mjs'

const fields = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { title: 'Title', type: 'string' }, { tab: 'main' }),
  field('stock', { title: 'Stock', type: 'integer', minimum: 1, maximum: 9 }, { tab: 'main' }),
  field('site', { title: 'Site', type: ['string', 'null'] }, { tab: 'more', rules: [{ rule: 'url', schemes: ['http', 'https'] }] }),
  field('limits', { title: 'Limits', type: 'object', additionalProperties: { type: 'integer' } }, { tab: 'more', kind: 'key_value' }),
  field('sizes', { title: 'Sizes', type: 'array', items: { type: 'object', properties: { width: { title: 'Width', type: 'integer', minimum: 1 } }, required: ['width'], additionalProperties: false } }, { tab: 'more', kind: 'repeater' }),
]
const schema = () => {
  const built = manifest({ fields: fields() })
  built.resources[0].layout = { tabs: [{ key: 'main', label: 'Main' }, { key: 'more', label: 'More' }], panels: [], wide: false }
  return built
}
const STORED = { id: 1, title: 'One', stock: 5, site: null, limits: { a: 1 }, sizes: [{ width: 2 }] }
const edit = (data = {}, patch = () => ({ body: written({ ...STORED, ...data }) })) =>
  mount('/resources/articles/records/1/edit', schema(), (method, path, body) => {
    if (method === 'PATCH') return patch(body)
    return path.startsWith('/resources/articles/records/1') ? { body: record({ ...STORED, ...data }, { version: 'v1' }) } : incidental(method, path)
  })
const summary = (app) => app.$('[data-error-summary]')?.textContent ?? ''
const active = (app) => app.dom.window.document.activeElement
const tab = (app, name) => app.click(app.$$('[role=tab]').find((candidate) => candidate.textContent.startsWith(name)))

test('the forms leave the browser\'s own checks to the summary', async () => {
  const app = await edit()
  assert.ok(app.$('form').noValidate)
})

test('an invalid field on another tab stops Save, is named, and is shown', async () => {
  const app = await edit()
  await tab(app, 'More')
  await app.type(group(app, 'site').querySelector('input'), 'not a url')
  await tab(app, 'Main')
  await app.submit()
  await sleep(50)
  assert.deepEqual(app.writes(), [])
  assert.match(summary(app), /Site.*Enter a full address/)
  assert.ok(active(app) === group(app, 'site').querySelector('input'), 'its tab opened and it has focus')
  await app.type(group(app, 'site').querySelector('input'), 'https://example.com/a')
  await app.submit()
  assert.deepEqual(app.writes().map((write) => write.body), [{ site: 'https://example.com/a' }])
})

test('a number out of range or not whole says so on its field', async () => {
  const app = await edit()
  for (const [text, says] of [['12', 'Must be at most 9.'], ['0', 'Must be at least 1.'], ['1.5', 'Enter a whole number.'], ['9007199254740991.5', 'Enter a whole number.']]) {
    await app.type(group(app, 'stock').querySelector('input'), text)
    await app.submit()
    assert.match(group(app, 'stock').textContent, new RegExp(says), text)
    assert.deepEqual(app.writes(), [])
  }
})

test('a nested value\'s problem is named by its place, and goes when its row is edited', async () => {
  const app = await edit()
  await tab(app, 'More')
  await app.type(group(app, 'sizes').querySelector('input[type=number]'), '0')
  await app.type(group(app, 'limits').querySelector('input[type=number]'), '1.5')
  await app.submit()
  assert.deepEqual(app.writes(), [])
  assert.match(summary(app), /Sizes › #1 › Width/)
  assert.match(summary(app), /Limits › a.*Enter a whole number/)
  await app.type(group(app, 'sizes').querySelector('input[type=number]'), '3')
  assert.doesNotMatch(summary(app), /Sizes/)
  await app.type(group(app, 'limits').querySelector('input[type=number]'), '4')
  await app.submit()
  assert.deepEqual(app.writes().map((write) => write.body), [{ limits: { a: 4 }, sizes: [{ width: 3 }] }])
})

test('a row\'s problem moves with its row and is gone at the next Save once it reads', async () => {
  const app = await edit({ sizes: [{ width: 2 }, { width: 3 }] })
  await tab(app, 'More')
  const widths = () => [...group(app, 'sizes').querySelectorAll('input[type=number]')]
  // Half-typed text (`1e`): the browser says so, and gives the page neither the text nor a change event.
  const halfTyped = widths()[0]
  Object.defineProperty(halfTyped, 'validity', { configurable: true, value: { badInput: true } })
  await app.submit()
  assert.match(summary(app), /Sizes › #1 › Width/)
  await press(app, 'ArrowDown', group(app, 'sizes').querySelector('[aria-describedby=backroom-reorder-hint]'), { altKey: true })
  await sleep(50)
  assert.match(summary(app), /Sizes › #2 › Width/)
  delete halfTyped.validity
  await app.type(group(app, 'limits').querySelector('input[type=number]'), '1.5')
  await app.submit()
  assert.doesNotMatch(summary(app), /Sizes/)
  assert.match(summary(app), /Limits/)
})

test('an element\'s own control that calls its text invalid stops a change to another field', async () => {
  const shown = [field('id', { type: 'integer' }, { writable: false }), field('title', { title: 'Title', type: 'string' }), field('area', { title: 'Area', type: 'string' }, { element: 'ext-area' })]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields: shown }), (method, path) =>
    path.startsWith('/resources/articles/records/1') ? { body: record({ id: 1, title: 'One', area: '12' }, { version: 'v1' }) } : incidental(method, path), { bootstrap: m32Boot(['ext-area']) })
  m32Define(app.dom.window, 'ext-area', M32_FIELD_PROPS)
  await m32Until(() => app.$('ext-area'))
  const own = app.dom.window.document.createElement('input')
  own.value = '12 acres'
  own.setCustomValidity('Not an area.')
  app.$('ext-area').append(own)
  await app.type(app.fieldInput('Title'), 'Two')
  await app.submit()
  assert.deepEqual(app.writes(), [])
  assert.match(summary(app), /Area.*Not an area\./)
})

test('a stored value that breaks a rule doesn\'t stop a change to another field', async () => {
  const app = await edit({ stock: 40, site: 'old' })
  await app.type(app.fieldInput('Title'), 'Two')
  await app.submit()
  assert.deepEqual(app.writes().map((write) => write.body), [{ title: 'Two' }])
})

test('a save that fails without naming a field moves focus to the reason, every time', async () => {
  const app = await edit({}, () => ({ status: 500, body: { error: { code: 'internal_error', message: 'The server is down.' } } }))
  await app.type(app.fieldInput('Title'), 'Two')
  for (let attempt = 0; attempt < 2; attempt++) {
    app.fieldInput('Title').focus()
    await app.submit()
    await sleep(50)
    assert.equal(active(app).getAttribute('role'), 'alert', `attempt ${attempt + 1}`)
    assert.match(active(app).textContent, /Could not save.*The server is down\./)
  }
})

test('a refusal that names a field leaves focus to that field', async () => {
  const app = await edit({}, () => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The title is taken.', fields: { title: ['Taken.'] } } } }))
  await app.type(app.fieldInput('Title'), 'Two')
  await app.submit()
  await sleep(50)
  assert.ok(active(app) === app.fieldInput('Title'))
})

test('a refusal that names a field the dialog doesn\'t have is shown and takes focus', async () => {
  const inline = m28bInline()
  inline.resources.find((resource) => resource.slug === 'cities').fields.push(field('code', { title: 'Code', type: 'string' }, { writable: false }))
  const app = await mount('/resources/articles/new', inline, (method, path) =>
    method === 'POST' && path === '/resources/cities' ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { code: ['The code is taken.'] } } } } : incidental(method, path))
  await app.click(group(app, 'city_id').querySelector('[data-inline-create]'))
  const dialog = app.$('[role=dialog]')
  await app.type(dialog.querySelector('[data-field=name] input'), 'Utrecht')
  await app.click(dialog.querySelector('button[type=submit]'))
  await sleep(50)
  assert.match(dialog.querySelector('[role=alert]')?.textContent ?? '', /Code.*The code is taken\./)
  assert.ok(active(app) === dialog.querySelector('[role=alert]'))
})

// --- Required text on edit ----------------------------------------------------------------------

const kept = { update_schema: { type: 'string', minLength: 1 }, required: true }
const editKept = (data) => {
  const stored = { id: 1, title: 'One', slug: 'one', stock: 5, note: 'n', ...data }
  return mount('/resources/articles/records/1/edit', manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('title', { title: 'Title', type: 'string' }, kept),
    field('slug', { title: 'Slug', type: 'string' }, { ...kept, required: false }),
    field('note', { title: 'Note', type: 'string' }),
    field('stock', { title: 'Stock', type: 'integer' }, { required: true }),
    field('live', { title: 'Live', type: 'boolean' }, { required: true }),
    field('secret', { title: 'Secret', type: 'string', minLength: 1, maxLength: 72 }, { ...kept, kind: 'password', write_only: true }),
  ] }), (method, path) => {
    if (method === 'PATCH') return { body: written(stored) }
    return path.startsWith('/resources/articles/records/1') ? { body: record(stored, { version: 'v1' }) } : incidental(method, path)
  })
}

test('an edit can\'t blank required text, and marks it', async () => {
  const app = await editKept()
  assert.match(group(app, 'title').textContent, /\*/)
  assert.match(group(app, 'slug').textContent, /\*/, 'text the server filled in on create can\'t be blanked either')
  for (const name of ['note', 'live', 'secret']) assert.doesNotMatch(group(app, name).textContent, /\*/, name)
  await app.type(app.fieldInput('Title'), '')
  await app.type(app.fieldInput('Slug'), '')
  await app.submit()
  assert.deepEqual(app.writes(), [])
  for (const name of ['title', 'slug']) assert.match(group(app, name).textContent, /This field is required/, name)
  await app.type(app.fieldInput('Title'), 'Two')
  await app.type(app.fieldInput('Slug'), 'one')
  await app.type(app.fieldInput('Note'), '')
  await app.submit()
  assert.deepEqual(app.writes().map((write) => write.body), [{ title: 'Two', note: '' }], 'optional text can still be blanked')
})

test('a record whose required text is already blank saves its other fields', async () => {
  const app = await editKept({ title: '' })
  await app.type(app.fieldInput('Note'), 'new')
  await app.submit()
  assert.deepEqual(app.writes().map((write) => write.body), [{ note: 'new' }], 'and neither the absent boolean nor the password is sent')
})
