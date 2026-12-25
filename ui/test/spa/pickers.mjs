// SPA tests: a belongs-to picker names the record it holds.
import assert from 'node:assert/strict'
import { incidental, mount, record, sleep, test } from './harness.mjs'
import { field, group, manifest } from './fixtures.mjs'

const RELATION = { relation: { target_resource: 'products', display_field: 'name' } }
const productField = (hints = {}) => field('product_id', { title: 'Product', type: ['integer', 'null'] }, { ...RELATION, ...hints })
const linesField = () => field('lines', {
  title: 'Lines',
  type: 'object',
  additionalProperties: false,
  required: ['rows'],
  properties: {
    version: { type: 'string' },
    rows: { type: 'array', maxItems: 50, items: { type: 'object', additionalProperties: false, properties: { id: { type: 'integer' }, product_id: productField() } } },
  },
}, { kind: 'inline_related', inline: { resource: 'lines', key: 'id', max_items: 50, can_create: true, can_update: true, can_delete: true, reorderable: false } })
const schema = (...fields) => manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), ...fields] })

const PAGE = [{ value: 1, label: 'Bench' }, { value: 2, label: 'Lamp' }]
const NAMES = { 1: 'Bench', 2: 'Lamp', 51: 'Ivory planter', 52: 'Clay pot' }
const params = (path) => new URL(path, 'http://x').searchParams
/** Options as the server answers them: a key needs a write purpose, and `set` the owner's id. */
const options = (path) => {
  const asked = params(path)
  const key = asked.get('key')
  if (key === null) return { body: { data: asked.get('q') ? PAGE.filter((option) => option.label.toLowerCase().includes(asked.get('q').toLowerCase())) : PAGE } }
  if (!asked.get('purpose') || (asked.get('purpose') === 'set' && !asked.get('id'))) return { status: 422, body: { error: { code: 'validation_failed', message: 'No.', fields: { key: ['No.'] } } } }
  return { body: { data: NAMES[key] ? [{ value: Number(key), label: NAMES[key] }] : [] } }
}
const api = (stored = {}) => (method, path) => {
  if (/^\/resources\/[a-z]+\/options/.test(path)) return options(path)
  if (method === 'GET' && path.startsWith('/resources/articles/records/1')) return { body: record({ id: 1, title: 'Order', ...stored.data }, { version: 'v1', labels: stored.labels ?? {}, ...(stored.inline ? { inline: stored.inline } : {}) }) }
  return incidental(method, path)
}
const probes = (app) => app.calls.map((call) => call.path).filter((path) => path.includes('/options') && params(path).has('key'))
const shown = (select) => select.selectedOptions[0].textContent

test('a picker names a value outside its first page of options, without asking', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(productField()), api({ data: { product_id: 51 }, labels: { product_id: { 51: 'Ivory planter' } } }))
  await sleep(300)
  assert.equal(shown(group(app, 'product_id').querySelector('select')), 'Ivory planter')
  assert.deepEqual(probes(app), [])
})

test('a picker the actor can\'t change names its value', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(productField({ writable: false, writable_on_update: false })), api({ data: { product_id: 51 }, labels: { product_id: { 51: 'Ivory planter' } } }))
  assert.equal(shown(group(app, 'product_id').querySelector('select')), 'Ivory planter')
  assert.ok(!app.calls.some((call) => call.path.includes('/options')))
})

test('a choice keeps its name when a later search leaves it out', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(productField()), api({ data: { product_id: null } }))
  await sleep(300)
  const select = () => group(app, 'product_id').querySelector('select')
  select().value = '2'
  select().dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(20)
  await app.type(group(app, 'product_id').querySelector('input'), 'bench')
  await sleep(300)
  assert.equal(select().value, '2')
  assert.equal(shown(select()), 'Lamp')
  assert.deepEqual(probes(app), [])
})

test('inline rows name their records, each asked for as its own', async () => {
  const inline = { lines: { rows: [{ id: 11, product_id: 51 }, { id: 12, product_id: 52 }], version: 'set1', labels: { product_id: { 51: 'Ivory planter' } } } }
  const app = await mount('/resources/articles/records/1/edit', schema(linesField()), api({ inline }))
  await sleep(500)
  const selects = () => [...group(app, 'lines').querySelectorAll('fieldset select')]
  assert.equal(shown(selects()[0]), 'Ivory planter')
  // The set doesn't name the second: it is asked for as the stored row's own value.
  assert.equal(shown(selects()[1]), 'Clay pot')
  assert.deepEqual(probes(app), ['/resources/lines/options?field=product_id&purpose=set&id=12&key=52'])
})

test('a prefilled key is asked for once, for a new record and a stored one', async () => {
  const created = await mount('/resources/articles/new?fill%5Bproduct_id%5D=51', schema(productField()), api())
  await sleep(500)
  assert.equal(shown(group(created, 'product_id').querySelector('select')), 'Ivory planter')
  assert.deepEqual(probes(created), ['/resources/articles/options?field=product_id&purpose=create&key=51'])

  const stored = await mount('/resources/articles/records/1/edit', schema(productField()), api({ data: { product_id: 51 } }))
  await sleep(500)
  assert.equal(shown(group(stored, 'product_id').querySelector('select')), 'Ivory planter')
  assert.deepEqual(probes(stored), ['/resources/articles/options?field=product_id&purpose=set&id=1&key=51'])
})

test('a record the actor may not read stays a number, asked for once', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(productField()), api({ data: { product_id: 99 } }))
  await sleep(500)
  const select = group(app, 'product_id').querySelector('select')
  assert.equal(shown(select), '#99')
  await app.type(group(app, 'product_id').querySelector('input'), 'lamp')
  await sleep(300)
  assert.equal(shown(group(app, 'product_id').querySelector('select')), '#99')
  assert.equal(probes(app).length, 1)
})

test('a name looked up for one controller value isn\'t shown for another', async () => {
  const city = field('city_id', { title: 'City', type: ['integer', 'null'] }, { relation: { target_resource: 'cities', display_field: 'name' }, kind: 'relation', relation_kind: 'belongs_to', picker: { purpose: 'write', with: ['country_id'] } })
  const asked = (path) => params(path).get('with[country_id]')
  const app = await mount('/resources/articles/records/1/edit', schema(field('country_id', { title: 'Country', type: 'integer' }), city), (method, path) => {
    if (path.includes('/options') && params(path).has('key')) return asked(path) === '1' ? { body: { data: [{ value: 51, label: 'Old town' }] }, delay: 600 } : { body: { data: [] } }
    if (path.includes('/options')) return { body: { data: [] } }
    return api({ data: { country_id: 1, city_id: 51 } })(method, path)
  })
  await sleep(300)
  assert.equal(probes(app).length, 1)
  await app.type(app.fieldInput('Country'), '2')
  await sleep(900)
  assert.deepEqual(probes(app).map(asked), ['1', '2'])
  assert.equal(shown(group(app, 'city_id').querySelector('select')), '#51')
})
