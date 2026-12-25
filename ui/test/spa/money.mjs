// SPA tests: amounts stored in the currency's smallest unit, shown, typed and filtered as money.
import assert from 'node:assert/strict'
import { incidental, mount, record, runView, sleep, test } from './harness.mjs'
import { field, group, m32Boot, m32Define, M32_FIELD_PROPS, m32Until, choose, manifest, press, written } from './fixtures.mjs'

const money = (code) => ({ type: 'currency', code, minor_units: true })
const FILTERS = ['eq', 'ne', 'gt', 'gte', 'lt', 'lte', 'in', 'null']
const amount = (name, code, extra = {}, hints = {}) => field(name, { title: name, type: 'integer', ...extra }, { display: money(code), show_in_list: true, filterable: true, filter_operators: FILTERS, ...hints })
const plain = (text) => text.replace(/[\u00a0\u202f]/g, ' ')

const LINES = field('lines', {
  title: 'Lines', type: 'object', additionalProperties: false, required: ['rows'],
  properties: { version: { type: 'string' }, rows: { type: 'array', maxItems: 50, items: { type: 'object', additionalProperties: false, properties: {
    id: { type: 'integer' },
    price: amount('price', 'EUR'),
    note: field('note', { type: 'string' }),
  } } } },
}, { kind: 'inline_related', inline: { resource: 'lines', key: 'id', foreign_key: 'invoice_id', order_by: 'position', max_items: 50, can_create: true, can_update: true, can_delete: true, reorderable: true } })

const FIELDS = () => [
  field('id', { type: 'integer' }, { writable: false }),
  field('name', { title: 'name', type: 'string' }),
  amount('total', 'EUR'),
  amount('tip', 'EUR', { type: ['integer', 'null'] }),
  amount('yen', 'JPY'),
  amount('dinar', 'KWD'),
  amount('forint', 'HUF', { minimum: 100000 }),
  amount('iraqi', 'IQD'),
]
const STORED = { id: 1, name: 'A', total: 19950, tip: null, yen: 1234, dinar: 1234567, forint: 1999000, iraqi: 1500000 }
const SHOWN = { total: '199.50', tip: '', yen: '1234', dinar: '1234.567', forint: '19990.00', iraqi: '1500.000' }

const edit = (data = {}, { inline, fields = FIELDS() } = {}) =>
  mount('/resources/articles/records/1/edit', manifest({ fields: inline ? [...fields, LINES] : fields }), (method, path) => {
    const lines = inline && { inline: { lines: { rows: inline, version: 'set1', labels: {} } } }
    if (method === 'PATCH') return { body: written({ ...STORED, ...data }, lines) }
    return path.startsWith('/resources/articles/records/1') ? { body: record({ ...STORED, ...data }, { version: 'v1', ...lines }) } : incidental(method, path)
  })
const input = (app, name) => group(app, name).querySelector('input')
const bodies = (app) => app.writes().map((write) => write.body)
const rows = (app) => [...group(app, 'lines').querySelectorAll('fieldset[data-path]')]
const cell = (row, column) => row.querySelector(`[data-path=${column}] input`)
const blur = async (app, element) => {
  element.dispatchEvent(new app.dom.window.FocusEvent('focusout', { bubbles: true }))
  await sleep(30)
}

test('the list and the record show an amount by the currency\'s ISO digits, whatever the browser\'s are', async () => {
  const app = await mount('/resources/articles', manifest({ fields: FIELDS() }), (method, path) =>
    path.startsWith('/resources/articles?') ? { body: { data: [STORED], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } } : incidental(method, path))
  const text = plain(app.$('table').textContent)
  for (const shown of ['€199.50', '¥1,234', '1,234.567', '19,990.00', '1,500.000']) assert.ok(text.includes(shown), `${shown} in ${text}`)
})

test('an amount is typed in the major unit and sent in the smallest', async () => {
  const app = await edit()
  for (const [name, shown] of Object.entries(SHOWN)) assert.equal(input(app, name).value, shown, name)
  assert.equal(group(app, 'total').querySelector('[data-currency]').textContent, '€')
  for (const [name, text] of [['total', '82.2'], ['yen', '-5'], ['dinar', '0.001'], ['forint', '2000'], ['iraqi', '.5'], ['tip', '3.']]) await app.type(input(app, name), text)
  assert.equal(input(app, 'total').value, '82.2', 'the text stays as typed')
  await blur(app, input(app, 'total'))
  assert.equal(input(app, 'total').value, '82.20')
  await app.submit()
  assert.deepEqual(bodies(app), [{ total: 8220, tip: 300, yen: -5, dinar: 1, forint: 200000, iraqi: 500 }])
})

test('an amount typed back to what it was isn\'t sent, and a cleared one is null', async () => {
  const app = await edit({ tip: 500 })
  await app.type(input(app, 'total'), '1')
  await app.type(input(app, 'total'), '199.5')
  await app.type(input(app, 'tip'), '')
  await app.submit()
  assert.deepEqual(bodies(app), [{ tip: null }])
})

test('amounts one cent apart above 2^53 stay exact, with and without JSON.rawJSON', async () => {
  const raw = Object.getOwnPropertyDescriptor(JSON, 'rawJSON')
  for (const native of [true, false]) {
    try {
      if (!native) delete JSON.rawJSON
      const stored = '{"data":{"id":1,"name":"A","total":9007199254740993},"labels":{},"version":"v1","actions":{}}'
      const app = await mount('/resources/articles/records/1/edit', manifest({ fields: FIELDS().slice(0, 3) }), (method) =>
        method === 'GET' ? { body: stored } : { body: '{"data":{"id":1},"version":"v2","links":{}}' })
      assert.equal(input(app, 'total').value, '90071992547409.93')
      await app.type(input(app, 'total'), '90071992547409.92')
      await app.submit()
      assert.match(app.raws.at(-1), /"total":9007199254740992\b/, `rawJSON ${native}`)

      const row = '{"data":{"id":1,"name":"A"},"labels":{},"version":"v1","actions":{},"inline":{"lines":{"rows":[{"id":11,"price":9007199254740993,"note":"a"}],"version":"set1","labels":{}}}}'
      const nested = await mount('/resources/articles/records/1/edit', manifest({ fields: [...FIELDS().slice(0, 2), LINES] }), (method) =>
        method === 'GET' ? { body: row } : { body: '{"data":{"id":1},"version":"v2","links":{}}' })
      await nested.type(cell(rows(nested)[0], 'price'), '90071992547409.92')
      await nested.submit()
      assert.match(nested.raws.at(-1), /"price":9007199254740992\b/, `a row's, rawJSON ${native}`)
    } finally {
      if (raw) Object.defineProperty(JSON, 'rawJSON', raw)
    }
  }
})

test('text that isn\'t plainly an amount blocks Save and is never rounded or guessed', async () => {
  const app = await edit()
  for (const text of ['82.205', '82,20', '1,234.50', '1 234', '€5', 'abc', '-', '.']) {
    await app.type(input(app, 'total'), text)
    await app.submit()
    assert.deepEqual(bodies(app), [], text)
    assert.match(group(app, 'total').textContent, /Enter an amount such as 1234\.50/, text)
    assert.equal(input(app, 'total').value, text)
  }
  await app.type(input(app, 'total'), '199.50')
  await app.type(input(app, 'yen'), '5.5')
  await app.submit()
  assert.match(group(app, 'yen').textContent, /Enter an amount such as 1234,/)
  await app.type(input(app, 'yen'), '1234')
  await app.type(input(app, 'tip'), '1,5')
  await app.submit()
  assert.deepEqual(bodies(app), [], 'a field that held nothing blocks too')
  await app.type(input(app, 'tip'), '1.5')
  await app.submit()
  assert.deepEqual(bodies(app), [{ tip: 150 }])
})

test('a refused amount says so once its field is left, and counts as an unsaved change', async () => {
  const app = await edit()
  await app.type(input(app, 'total'), '82,20')
  assert.doesNotMatch(group(app, 'total').textContent, /Enter an amount/, 'not while it is typed')
  await blur(app, input(app, 'total'))
  assert.match(group(app, 'total').textContent, /Enter an amount/)
  assert.equal(input(app, 'total').getAttribute('aria-invalid'), 'true')
  assert.match(app.$('form').textContent, /Unsaved changes \(1\)/)
  await app.type(input(app, 'forint'), '5')
  await blur(app, input(app, 'forint'))
  assert.match(plain(group(app, 'forint').textContent), /Must be at least .*1,000\.00/)
  await app.submit()
  assert.deepEqual(bodies(app), [])
})

test('a refused amount whose input goes away leaves the old amount, not its first digits', async () => {
  const paid = field('paid', { title: 'paid', type: 'boolean' })
  const fields = [...FIELDS().slice(0, 2), paid, amount('total', 'EUR', {}, { visible_when: { op: 'eq', col: 'paid', val: true } })]
  const app = await edit({ paid: true }, { fields })
  await app.type(input(app, 'total'), '1')
  await app.type(input(app, 'total'), '1,234.50')
  const toggle = () => app.click(group(app, 'paid').querySelector('input,[role=switch]'))
  await toggle()
  assert.ok(!group(app, 'total'), 'hidden')
  await toggle()
  assert.equal(input(app, 'total').value, '199.50')
  await app.type(app.fieldInput('name'), 'B')
  await app.submit()
  assert.deepEqual(bodies(app), [{ name: 'B' }])
})

test('an element defined late waits for a refused amount', async () => {
  const fields = [...FIELDS().slice(0, 2), amount('total', 'EUR', {}, { element: 'ext-amount' })]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) =>
    method === 'PATCH' ? { body: written(STORED) } : path.startsWith('/resources/articles/records/1') ? { body: record(STORED, { version: 'v1' }) } : incidental(method, path), { bootstrap: m32Boot(['ext-amount']) })
  await app.type(input(app, 'total'), '1999')
  await app.type(input(app, 'total'), '1999,50')
  m32Define(app.dom.window, 'ext-amount', M32_FIELD_PROPS)
  await sleep(100)
  assert.ok(app.$('ext-amount') === null)
  assert.equal(input(app, 'total').value, '1999,50', 'nothing typed is lost')
  await app.type(input(app, 'total'), '1999.50')
  await m32Until(() => app.$('ext-amount'))
  assert.equal(app.$('ext-amount').values.value, 199950)
})

test('an amount from before its rule, typed back, doesn\'t stop a change to another field', async () => {
  const app = await edit({ forint: 50000 })
  await app.type(input(app, 'forint'), '400')
  await app.type(input(app, 'forint'), '500.00')
  await blur(app, input(app, 'forint'))
  await app.type(app.fieldInput('name'), 'B')
  await app.submit()
  assert.deepEqual(bodies(app), [{ name: 'B' }])
})

test('nothing is evaluated from an amount that can\'t be read', async () => {
  const schema = manifest({ fields: FIELDS().slice(0, 3) })
  const plan = { evaluates_on: ['total'], choices: [], derived: [{ name: 'tax', label: 'Tax', depends_on: ['total'] }] }
  schema.resources[0].evaluation = { create: plan, update: plan }
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
    if (path.endsWith('/evaluate')) return { body: { today: '2026-03-08', conditions: [], choices: [], derived: [{ name: 'tax', value: '1' }] } }
    return path.startsWith('/resources/articles/records/1') ? { body: record(STORED, { version: 'v1' }) } : incidental(method, path)
  })
  await sleep(400)
  const asked = () => app.writes().filter((write) => write.path.endsWith('/evaluate')).length
  const before = asked()
  await app.type(input(app, 'name'), 'B')
  await app.type(input(app, 'total'), '5')
  await app.type(input(app, 'total'), '5,')
  await sleep(500)
  assert.equal(asked(), before)
  await app.type(input(app, 'total'), '5.1')
  await sleep(500)
  assert.equal(asked(), before + 1)
})

test('a refused amount in an inline row blocks Save, follows its row, and goes with it', async () => {
  const inline = () => [{ id: 11, price: 100, note: 'a' }, { id: 12, price: 200, note: 'b' }]
  const app = await edit({}, { inline: inline() })
  assert.deepEqual(rows(app).map((row) => cell(row, 'price').value), ['1.00', '2.00'])
  await app.type(cell(rows(app)[0], 'price'), '1,5')
  await app.type(cell(rows(app)[1], 'note'), 'c')
  await app.submit()
  assert.deepEqual(bodies(app), [])
  assert.match(app.$('[data-error-summary]').textContent, /Lines › #1 › price.*Enter an amount/)
  await press(app, 'ArrowDown', rows(app)[0].querySelector('[aria-describedby=backroom-reorder-hint]'), { altKey: true })
  await sleep(50)
  assert.deepEqual(rows(app).map((row) => cell(row, 'price').value), ['2.00', '1,5'], 'the text moved with its row')
  await app.submit()
  assert.deepEqual(bodies(app), [])
  await app.type(cell(rows(app)[1], 'price'), '1.5')
  await app.submit()
  assert.deepEqual(bodies(app), [{ lines: { rows: [{ id: 12, note: 'c' }, { id: 11, price: 150 }], version: 'set1' } }])

  const removed = await edit({}, { inline: inline() })
  await removed.type(cell(rows(removed)[0], 'price'), '1,5')
  await removed.click(rows(removed)[0].querySelector('button[aria-label="Remove row"]'))
  await removed.submit()
  assert.deepEqual(bodies(removed), [{ lines: { rows: [{ id: 12 }], version: 'set1' } }])
})

test('an amount with offered values is chosen from them', async () => {
  const fields = [...FIELDS().slice(0, 2), amount('total', 'EUR', {}, { options: 'dynamic' })]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => {
    if (path.startsWith('/resources/articles/options')) return { body: { data: [{ value: 500, label: 'Small' }, { value: 1000, label: 'Large' }] } }
    return path.startsWith('/resources/articles/records/1') ? { body: method === 'PATCH' ? written(STORED) : record({ ...STORED, total: 500 }, { version: 'v1' }) } : incidental(method, path)
  })
  await m32Until(() => group(app, 'total').querySelector('option[value="1000"]'))
  await choose(app, group(app, 'total').querySelector('select'), '1000')
  await app.submit()
  assert.deepEqual(bodies(app), [{ total: 1000 }])
})

test('a frozen query says the same amount however its condition was written', async () => {
  const schema = manifest({ fields: FIELDS().slice(0, 3) })
  schema.resources[0].filters = [{ name: 'tier', label: 'Tier', help: null, input_schema: { type: 'string' } }]
  for (const [target_query, says] of [
    [{ filters: { total: { eq: '5000' } } }, /total is €50\.00/],
    [{ inputs: { total: '5000' } }, /total is €50\.00/],
    [{ inputs: { tier: '5000' } }, /Tier: 5000/],
  ]) {
    const app = await mount('/runs/r1', schema, (method, path) =>
      path === '/runs/r1' ? { body: { data: runView('r1', { target_query }), actors: { human: {}, agent: {}, service: {} } } } : incidental(method, path))
    assert.match(plain(app.$('main').textContent), says)
  }
})

test('a money filter reads and shows the major unit, and the address keeps the smallest', async () => {
  const lists = []
  const reply = (method, path) => {
    if (!path.startsWith('/resources/articles?')) return incidental(method, path)
    lists.push(path)
    return { body: { data: [STORED], page: 1, per_page: 25, total: 1, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
  }
  const app = await mount('/resources/articles?filter[total][gte]=5000&filter[total][lte]=19950', manifest({ fields: FIELDS() }), reply)
  const search = () => decodeURIComponent(app.dom.window.location.search)
  const panel = () => app.$('input[aria-label="total"]')
  assert.match(plain(app.$('[data-chip=total]').textContent), /total.*€50\.00 – €199\.50/)
  await app.click(app.$('[data-chip=total] [data-values]'))
  assert.equal(panel().value, '50.00..199.50', 'it reopens as it was typed')
  await app.type(panel(), '>=82,20')
  await press(app, 'Enter', panel())
  assert.match(app.$('[data-number-preview]').textContent, /Enter an amount such as 1234\.50/)
  assert.equal(search(), '?filter[total][gte]=5000&filter[total][lte]=19950', 'and nothing applies')
  await app.type(panel(), '>=82.2')
  assert.equal(plain(app.$('[data-number-preview]').textContent), 'total ≥ €82.20')
  await press(app, 'Enter', panel())
  assert.equal(search(), '?filter[total][gte]=8220')
  assert.match(plain(app.$('[data-chip=total]').textContent), /≥\s*€82\.20/)
  assert.match(decodeURIComponent(lists.at(-1)), /filter\[total\]\[gte\]=8220/)
  const { parseNumber, numberText, numberPreview } = app.dom.window.__backroomFilters
  const read = (text, minor) => {
    const parsed = parseNumber(text, { integer: true, minor, label: 'Total' })
    return parsed.error ?? parsed.conditions.map((condition) => `${condition.op} ${condition.value}`).join(' & ')
  }
  for (const [text, code, expected] of [
    ['>=50', 'EUR', 'gte 5000'], ['82.2', 'EUR', 'eq 8220'], ['-1.05..2', 'EUR', 'gte -105 & lte 200'], ['>1500', 'JPY', 'gt 1500'],
    ['1.5', 'KWD', 'eq 1500'], ['1.5', 'IQD', 'eq 1500'], ['19990', 'HUF', 'eq 1999000'], ['!=0', 'EUR', 'ne 0'],
  ]) {
    assert.equal(read(text, code), expected, text)
    const conditions = parseNumber(text, { integer: true, minor: code }).conditions
    assert.equal(read(numberText(conditions, code), code), expected, `${text} reopens as itself`)
  }
  for (const [text, code] of [['82,20', 'EUR'], ['82.205', 'EUR'], ['1.5', 'JPY'], ['1..2,5', 'EUR']]) assert.match(read(text, code), /Enter an amount such as/, text)
  assert.equal(read('90071992547409.93..90071992547409.92', 'EUR'), 'Put the smaller number first', 'range ends compare exactly')
  assert.equal(read('90071992547409.92..90071992547409.93', 'EUR'), 'gte 9007199254740992 & lte 9007199254740993')
  for (const value of ['5000', '+5000']) {
    assert.equal(plain(numberPreview('Total', [{ op: 'gte', value }], 'EUR')), 'Total ≥ €50.00')
    assert.equal(numberText([{ op: 'gte', value }], 'EUR'), '>=50.00')
  }
})
