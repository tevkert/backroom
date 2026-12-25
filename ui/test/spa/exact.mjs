import assert from 'node:assert/strict'
import { mount, test } from './harness.mjs'
import { field, manifest } from './fixtures.mjs'

const key = '9007199254740993'
const account = '9007199254740995'
const changed = '9007199254740997'

async function withRuntime({ rawJSON, source }, fn) {
  const raw = Object.getOwnPropertyDescriptor(JSON, 'rawJSON')
  const parse = JSON.parse
  try {
    if (!rawJSON) delete JSON.rawJSON
    if (source !== 'native') {
      JSON.parse = (text, revive) => typeof revive !== 'function' ? parse(text) : parse(text, function (k, v) {
        return revive.call(this, k, v, source === 'empty' ? {} : undefined)
      })
    }
    const probe = () => {
      assert.equal(typeof JSON.rawJSON, rawJSON ? 'function' : 'undefined')
      const context = JSON.parse(key, (_k, _v, context) => context)
      assert.deepEqual(context, source === 'native' ? { source: key } : source === 'empty' ? {} : undefined)
    }
    probe()
    await fn(probe)
  } finally {
    JSON.parse = parse
    if (raw) Object.defineProperty(JSON, 'rawJSON', raw)
  }
}

for (const [label, rawJSON, source] of [
  ['native', true, 'native'], ['no rawJSON', false, 'native'], ['no context', true, 'none'],
  ['context without source', true, 'empty'], ['neither', false, 'none'],
]) {
  test('exact record integers with ' + label, async () => {
    await withRuntime({ rawJSON, source }, async (probe) => {
      const schema = manifest({ fields: [
        field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
        field('account', { type: 'integer' }, { show_in_list: true }),
        field('name', { type: 'string' }),
        field('choice', { type: 'integer', enum: [12345], oneOf: [{ const: 12345, title: 'Large' }] }, { show_in_list: true }),
      ] })
      const body = JSON.stringify(schema).replaceAll('12345', key)
      const row = '{"id":' + key + ',"account":' + account + ',"name":"Old","choice":' + key + '}'
      const list = () => ({ body: '{"data":[' + row + '],"page":1,"per_page":25,"total":1,"has_more":false,"has_more_exact":true,"total_exact":true,"labels":{}}' })
      const app = await mount('/resources/articles', { __reply: { body, headers: { etag: '"large"' } } }, list, { before: probe })
      assert.ok(app.$$('a').some((a) => a.getAttribute('href') === '/admin/resources/articles/records/' + key))
      assert.ok(app.dom.window.document.body.textContent.includes(account))
      const { display, ExactInteger } = app.dom.window.__backroomJson
      assert.equal(display({ x: [new ExactInteger(key)] }), '{"x":[' + key + ']}')
      const cache = 'backroom:main:schema'
      const stored = app.dom.window.sessionStorage.getItem(cache)
      assert.ok(stored?.includes('"enum":[' + key + ']'))
      const warm = await mount('/resources/articles', { __reply: { status: 304, body: null, headers: { etag: '"large"' } } }, list, {
        before(win) { win.sessionStorage.setItem(cache, stored) },
      })
      assert.ok(warm.dom.window.document.body.textContent.includes('Large'))
      for (const [name, value, expected] of [['name', 'New', '{"name":"New"}'], ['account', changed, '{"account":' + changed + '}']]) {
        const edit = await mount('/resources/articles/records/' + key + '/edit', body, (method) => method === 'GET'
          ? { body: '{"data":' + row + ',"labels":{},"version":"v1","actions":{}}' }
          : { body: '{"data":' + row + ',"version":"v2","links":{}}' })
        await edit.type(edit.fieldInput(name), value)
        await edit.submit()
        assert.deepEqual(edit.raws, [expected])
      }
    })
  })
}

test('exact reader matches JSON.parse and the native source reviver', async () => {
  const app = await mount('/resources/articles', manifest({ fields: [field('id', { type: 'integer' })] }), () => ({ body: { data: [], page: 1, per_page: 25, total: 0, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }))
  const { readJson, ExactInteger } = app.dom.window.__backroomJson
  for (const text of [
    ' \t{"a" :[null, true,false,{"x": -0,"y":1.25e+2,"z":0.1E-5}]} \n',
    '{"__proto__":3,"a":1,"a":2,"1":"001","2":" 9","3":"9:"}',
    '["\\ud83d\\ude00","\\ud800","\\n\\t\\"\\\\", "9007199254740993", "", -0]',
    '[9007199254740993,-9223372036854775808,1e100,1e400,9007199254740993.0]',
    '{"x":9007199254740993,"x":1,"3":[9007199254740995]}',
  ]) {
    const expected = JSON.parse(text, (_key, v, context) => typeof v === 'number' && !Number.isSafeInteger(v) && /^-?\d+$/.test(context.source) ? new ExactInteger(context.source) : v)
    assert.deepEqual(readJson(text), expected)
  }
  for (const bad of ['01', '{1:true}', '[1,]', '{"a":}', '"\\x"', '[false', '1e-', 'null true']) assert.throws(() => readJson(bad), SyntaxError)
})
