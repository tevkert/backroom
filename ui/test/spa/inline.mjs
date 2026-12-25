// SPA tests: inline child rows on a form and the record page, and the reorder handle.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { incidental, mount, record, sleep, test } from './harness.mjs'
import { field, group, manifest, moveItem, press, written } from './fixtures.mjs'

const HINTS = { resource: 'lines', key: 'id', foreign_key: 'invoice_id', order_by: 'position', max_items: 50, can_create: true, can_update: true, can_delete: true, reorderable: true }

/** An inline field `lines` (SKU, Quantity, and a read-only product link) as the manifest sends it. */
const linesField = (inline = {}, hints = {}) => field('lines', {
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
          product_id: field('product_id', { title: 'Product', type: ['integer', 'null'] }, { writable: false, relation: { target_resource: 'products', display_field: 'name' } }),
        },
      },
    },
  },
}, { kind: 'inline_related', inline: { ...HINTS, ...inline }, ...hints })

const schema = (inline, hints) => manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), linesField(inline, hints)] })
const ROWS = () => [{ id: 11, sku: 'A', quantity: 1, product_id: 5 }, { id: 12, sku: 'B', quantity: 2, product_id: null }, { id: 13, sku: 'C', quantity: 3, product_id: null }]
const SET = (extra = {}) => ({ rows: ROWS(), version: 'set1', labels: { product_id: { 5: 'Widget' } }, ...extra })
const invoice = (set = SET(), version = 'v1') => ({ body: record({ id: 1, title: 'Invoice' }, { version, inline: { lines: set } }) })

const rows = (app) => [...group(app, 'lines').querySelectorAll('fieldset[data-path]')]
const input = (row, column) => row.querySelector(`[data-path=${column}] input`)
const skus = (app) => rows(app).map((row) => input(row, 'sku').value)
const handle = (item) => item.querySelector('[aria-describedby=backroom-reorder-hint]')

test('inline rows edit with the record: kept rows send their id and changed columns, new rows their columns, with the version', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) =>
    method === 'PATCH' ? { body: written({ id: 1, title: 'Invoice' }, { inline: { lines: SET({ version: 'set2' }) } }) } : path.startsWith('/resources/articles/records/1') ? invoice() : incidental(method, path))
  assert.deepEqual(skus(app), ['A', 'B', 'C'])
  assert.ok(input(rows(app)[0], 'product_id') === null || input(rows(app)[0], 'product_id').disabled, 'a column the actor can\'t write is read-only')
  await app.type(input(rows(app)[1], 'quantity'), '5')
  await app.click([...group(app, 'lines').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Add row'))
  assert.equal(rows(app).length, 4)
  assert.equal(input(rows(app)[3], 'quantity').value, '1', 'a new row starts from the columns\' defaults')
  await app.type(input(rows(app)[3], 'sku'), 'D')
  await app.click(rows(app)[0].querySelector('button[aria-label="Remove row"]'))
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { lines: { rows: [{ id: 12, quantity: 5 }, { id: 13 }, { quantity: 1, sku: 'D' }], version: 'set1' } })
})

test('a save that leaves the rows alone doesn\'t send them, and the record page shows the reply\'s rows', async () => {
  let saved = false
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) => {
    if (method === 'PATCH') {
      saved = true
      return { body: written({ id: 1, title: 'Renamed' }, { inline: { lines: SET({ rows: [{ id: 11, sku: 'A2', quantity: 1, product_id: 5 }], version: 'set2' }) } }) }
    }
    if (!path.startsWith('/resources/articles/records/1')) return incidental(method, path)
    // The record page's own read is slow: what it shows first is the write's reply.
    return saved ? { ...invoice(), delay: 2000 } : invoice()
  })
  await app.type(app.fieldInput('title'), 'Renamed')
  // A row edited and edited back is unchanged too.
  await app.type(input(rows(app)[0], 'sku'), 'Z')
  await app.type(input(rows(app)[0], 'sku'), 'A')
  await app.submit()
  await sleep(200)
  assert.deepEqual(app.writes()[0].body, { title: 'Renamed' })
  const table = app.$('[data-inline-table]')
  assert.ok(table, 'the record page shows the rows')
  assert.match(table.textContent, /A2/, 'from the write reply')
  assert.match(table.textContent, /Widget/, 'a belongs-to value by its label')
})

test('a row\'s error shows under it and in the summary, takes focus, and follows the row when it moves', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) =>
    method === 'PATCH'
      ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { lines: ['1 problem in this field.'] }, paths: [{ field: 'lines', path: [2, 'quantity'], message: 'Too many.' }] } } }
      : path.startsWith('/resources/articles/records/1') ? invoice() : incidental(method, path))
  await app.type(input(rows(app)[2], 'quantity'), '300')
  await app.submit()
  await sleep(100)
  assert.match(rows(app)[2].textContent, /Too many\./)
  const summary = () => app.$$('[data-error-summary] li').find((item) => item.textContent.includes('›'))
  assert.equal(summary().textContent, 'Lines › #3 › Quantity: Too many.')
  assert.ok(app.dom.window.document.activeElement === input(rows(app)[2], 'quantity'), 'the row\'s input took focus')
  await press(app, 'ArrowUp', handle(rows(app)[2]), { altKey: true })
  await sleep(50)
  assert.deepEqual(skus(app), ['A', 'C', 'B'])
  assert.match(rows(app)[1].textContent, /Too many\./, 'the error moved with its row')
  assert.doesNotMatch(rows(app)[2].textContent, /Too many\./)
  assert.equal(summary().textContent, 'Lines › #2 › Quantity: Too many.')
})

test('a 409 on a save with rows says the lines changed; Overwrite resends only the other fields, Reload takes the newer rows', async () => {
  let patches = 0
  const latest = SET({ rows: [{ id: 11, sku: 'A', quantity: 9, product_id: null }], version: 'set2' })
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) => {
    if (method === 'PATCH') {
      patches += 1
      return patches === 1 ? { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } } : { body: written({ id: 1, title: 'Mine' }, { inline: { lines: latest } }) }
    }
    if (!path.startsWith('/resources/articles/records/1')) return incidental(method, path)
    return patches === 0 ? invoice() : invoice(latest, 'v2')
  })
  await app.type(app.fieldInput('title'), 'Mine')
  await app.type(input(rows(app)[0], 'quantity'), '4')
  await app.submit()
  await sleep(200)
  const dialog = app.$('[role=dialog]')
  assert.match(dialog.textContent, /Lines changed/)
  assert.ok(app.button('Overwrite with mine') === undefined)
  await app.click(app.button('Overwrite the other fields'))
  assert.deepEqual(app.writes()[1].body, { title: 'Mine' }, 'without the rows')
  assert.equal(app.preconditions[1], '"v2"', 'at the newer version')

  // Reload: the rows and their version are the newer ones.
  patches = 0
  const again = await mount('/resources/articles/records/1/edit', schema(), (method, path) => {
    if (method === 'PATCH') {
      patches += 1
      return patches === 1 ? { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } } : { body: written({ id: 1, title: 'Invoice' }, { inline: { lines: latest } }) }
    }
    if (!path.startsWith('/resources/articles/records/1')) return incidental(method, path)
    return patches === 0 ? invoice() : invoice(latest, 'v2')
  })
  await again.type(input(rows(again)[0], 'quantity'), '4')
  await again.submit()
  await sleep(200)
  assert.ok(again.button('Overwrite the other fields') === undefined, 'nothing else to overwrite')
  await again.click(again.button('Reload'))
  assert.deepEqual(skus(again), ['A'])
  assert.equal(input(rows(again)[0], 'quantity').value, '9')
  await again.type(input(rows(again)[0], 'quantity'), '8')
  await again.submit()
  assert.deepEqual(again.writes()[1].body, { lines: { rows: [{ id: 11, quantity: 8 }], version: 'set2' } })
})

test('the hints: a locked set is read-only with a link to its rows, no Remove on kept rows without delete, no handle without reorder', async () => {
  const locked = await mount('/resources/articles/records/1/edit', schema(), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice(SET({ locked: true })) : incidental(method, path)))
  const note = group(locked, 'lines').querySelector('[data-inline-locked]')
  assert.match(note.textContent, /Edit these on the lines page\./)
  assert.equal(note.querySelector('a').getAttribute('href'), '/admin/resources/lines?filter%5Binvoice_id%5D%5Beq%5D=1')
  assert.ok(rows(locked).every((row) => input(row, 'sku').disabled), 'every input is read-only')
  assert.equal(group(locked, 'lines').querySelectorAll('button').length, 0, 'no Add, Remove or handle')
  // A viewer the hints don't name the foreign key to gets the whole list.
  const unnamed = await mount('/resources/articles/records/1/edit', schema({ foreign_key: undefined, order_by: undefined }), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice(SET({ locked: true })) : incidental(method, path)))
  assert.equal(group(unnamed, 'lines').querySelector('[data-inline-locked] a').getAttribute('href'), '/admin/resources/lines')

  const keeper = await mount('/resources/articles/records/1/edit', schema({ can_delete: false, reorderable: false }), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice() : incidental(method, path)))
  assert.equal(group(keeper, 'lines').querySelectorAll('button[aria-label="Remove row"]').length, 0)
  assert.ok(handle(rows(keeper)[0]) === null)
  await keeper.click([...group(keeper, 'lines').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Add row'))
  assert.equal(rows(keeper).length, 4, 'a new row is added at the end')
  assert.ok(rows(keeper)[3].querySelector('button[aria-label="Remove row"]'), 'a new row can be removed')
  assert.ok(handle(rows(keeper)[3]) === null)
})

test('the reorder handle: Alt+↓ moves and announces without opening the menu, the menu moves, a drag moves, Escape cancels', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice() : incidental(method, path)))
  const region = app.$('[data-announcer]')
  assert.ok(region, 'the live region exists before the first move')
  assert.equal(region.getAttribute('aria-live'), 'polite')
  const first = handle(rows(app)[0])
  assert.equal(first.getAttribute('aria-label'), 'Move #1')
  assert.match(app.$('#backroom-reorder-hint').textContent, /Alt/)
  first.focus()
  const event = await press(app, 'ArrowDown', first, { altKey: true })
  assert.ok(event.defaultPrevented)
  assert.deepEqual(skus(app), ['B', 'A', 'C'])
  assert.ok(app.$('[role=menu]') === null, 'the menu stayed closed')
  assert.ok(app.dom.window.document.activeElement === handle(rows(app)[1]), 'focus stays on the moved row\'s handle')
  await sleep(60)
  assert.equal(region.textContent, 'Moved #1 to position 2 of 3.')

  // A click opens the menu; Move to bottom.
  await moveItem(app, rows(app)[0], 'Move to bottom')
  assert.deepEqual(skus(app), ['A', 'C', 'B'])

  // A pointer drag from the first row to below the last row's midpoint.
  rows(app).forEach((row, index) => { row.getBoundingClientRect = () => ({ top: index * 100, bottom: index * 100 + 100, height: 100, left: 0, right: 300, width: 300, x: 0, y: index * 100 }) })
  const pointer = (target, type, clientY) => target.dispatchEvent(new app.dom.window.MouseEvent(type, { bubbles: true, cancelable: true, clientX: 10, clientY, button: 0 }))
  let grip = handle(rows(app)[0])
  pointer(grip, 'pointerdown', 10)
  pointer(grip, 'pointermove', 12)
  pointer(grip, 'pointermove', 260)
  assert.ok(rows(app)[0].hasAttribute('data-dragging'))
  assert.ok(rows(app)[2].hasAttribute('data-drop'))
  pointer(grip, 'pointerup', 260)
  await sleep(50)
  assert.deepEqual(skus(app), ['C', 'B', 'A'])
  await app.click(grip)
  assert.ok(app.$('[role=menu]') === null, 'the click that ends a drag doesn\'t open the menu')

  // Escape during a drag: nothing moves, and the click after it opens nothing.
  grip = handle(rows(app)[0])
  pointer(grip, 'pointerdown', 10)
  pointer(grip, 'pointermove', 260)
  await press(app, 'Escape', app.dom.window.document.body)
  assert.ok(!rows(app).some((row) => row.hasAttribute('data-drop')))
  pointer(grip, 'pointerup', 260)
  await app.click(grip)
  await sleep(50)
  assert.deepEqual(skus(app), ['C', 'B', 'A'])
  assert.ok(app.$('[role=menu]') === null)
})

test('a tag chip has its own handle (24 px), Alt+↓ moves the tag; a multi-select has none', async () => {
  const fields = [
    field('id', { type: 'integer' }, { writable: false }),
    field('labels', { type: 'array', items: { type: 'string' } }, { kind: 'tags' }),
    field('channels', { type: 'array', items: { type: 'string', enum: ['web', 'shop'] } }, { kind: 'multi_select' }),
  ]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) =>
    method === 'PATCH' ? { body: written({ id: 1, labels: ['b', 'a'], channels: [] }) } : path.startsWith('/resources/articles/records/1') ? { body: record({ id: 1, labels: ['a', 'b'], channels: [] }) } : incidental(method, path))
  const chips = () => [...group(app, 'labels').querySelectorAll('[data-chip]')]
  const grip = handle(chips()[0])
  assert.equal(grip.getAttribute('aria-label'), 'Move a')
  assert.match(grip.className, /\bsize-6\b/, 'a target of 24 × 24 px')
  await press(app, 'ArrowDown', grip, { altKey: true })
  assert.deepEqual(chips().map((chip) => chip.textContent), ['b', 'a'])
  assert.ok(group(app, 'channels').querySelector('[aria-describedby=backroom-reorder-hint]') === null)
  await app.submit()
  assert.deepEqual(app.writes()[0].body, { labels: ['b', 'a'] })
})

test('the record page lists the rows in a read-only table, with a locked set\'s link', async () => {
  const app = await mount('/resources/articles/records/1', schema(), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice(SET({ locked: true })) : incidental(method, path)))
  const table = app.$('[data-inline-table]')
  assert.deepEqual([...table.querySelectorAll('th')].map((cell) => cell.textContent), ['SKU', 'Quantity', 'Product'])
  assert.equal(table.querySelectorAll('tbody tr').length, 3)
  assert.match(table.querySelector('tbody tr').textContent, /Widget/)
  assert.ok(table.querySelector('[data-inline-locked] a'))
})

test('nothing uses native drag and drop', () => {
  const sources = (dir) => readdirSync(dir).flatMap((name) => (statSync(join(dir, name)).isDirectory() ? sources(join(dir, name)) : /\.tsx?$/.test(name) ? [join(dir, name)] : []))
  for (const path of sources(new URL('../../src', import.meta.url).pathname)) {
    assert.doesNotMatch(readFileSync(path, 'utf8'), /draggable|onDrag|onDrop|dragstart/i, path)
  }
})

test('a 409 from another change on a save of rows alone: Overwrite resends the rows, under their own version', async () => {
  let patches = 0
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) => {
    if (method === 'PATCH') {
      patches += 1
      return patches === 1 ? { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } } : { body: written({ id: 1, title: 'Renamed' }, { inline: { lines: SET() } }) }
    }
    if (!path.startsWith('/resources/articles/records/1')) return incidental(method, path)
    // Someone renamed the invoice; its rows are as the form read them.
    return patches === 0 ? invoice() : { body: record({ id: 1, title: 'Renamed' }, { version: 'v2', inline: { lines: SET() } }) }
  })
  await app.type(input(rows(app)[0], 'quantity'), '4')
  await app.submit()
  await sleep(200)
  const dialog = app.$('[role=dialog]')
  assert.doesNotMatch(dialog.textContent, /Lines changed/)
  assert.ok(app.button('Overwrite the other fields') === undefined)
  await app.click(app.button('Overwrite with mine'))
  assert.deepEqual(app.writes()[1].body, { lines: { rows: [{ id: 11, quantity: 4 }, { id: 12 }, { id: 13 }], version: 'set1' } })
  assert.equal(app.preconditions[1], '"v2"', 'at the newer version')
})

test('the reorder handle: a lost pointer capture cancels, a key press after a cancelled drag opens the menu, and leaving drops the listener', async () => {
  const app = await mount('/resources/articles/records/1/edit', schema(), (method, path) => (path.startsWith('/resources/articles/records/1') ? invoice() : incidental(method, path)))
  const window = app.dom.window
  rows(app).forEach((row, index) => { row.getBoundingClientRect = () => ({ top: index * 100, bottom: index * 100 + 100, height: 100, left: 0, right: 300, width: 300, x: 0, y: index * 100 }) })
  const pointer = (target, type, clientY) => target.dispatchEvent(new window.MouseEvent(type, { bubbles: true, cancelable: true, clientX: 10, clientY, button: 0 }))
  const grip = handle(rows(app)[0])
  // The browser takes the capture away mid-drag: nothing moves.
  pointer(grip, 'pointerdown', 10)
  pointer(grip, 'pointermove', 260)
  assert.ok(rows(app)[2].hasAttribute('data-drop'))
  pointer(grip, 'lostpointercapture', 260)
  assert.ok(!rows(app).some((row) => row.hasAttribute('data-drop') || row.hasAttribute('data-dragging')))
  pointer(grip, 'pointerup', 260)
  await sleep(50)
  assert.deepEqual(skus(app), ['A', 'B', 'C'])

  // Escape, then the pointer let go elsewhere (no click on the handle): Enter still opens the menu.
  pointer(grip, 'pointerdown', 10)
  pointer(grip, 'pointermove', 260)
  await press(app, 'Escape', window.document.body)
  pointer(window.document.body, 'pointerup', 260)
  grip.focus()
  await press(app, 'Enter', grip)
  await app.click(grip)
  assert.ok(app.$('[role=menu]'), 'the menu opened')
  await press(app, 'Escape', app.$('[role=menu]'))

  // A drag the form doesn't outlive leaves no key listener on the window.
  const added = []
  const removed = []
  const add = window.addEventListener.bind(window)
  const remove = window.removeEventListener.bind(window)
  window.addEventListener = (type, listener, options) => { if (type === 'keydown') added.push(listener); return add(type, listener, options) }
  window.removeEventListener = (type, listener, options) => { if (type === 'keydown') removed.push(listener); return remove(type, listener, options) }
  pointer(handle(rows(app)[0]), 'pointerdown', 10)
  assert.equal(added.length, 1)
  window.history.pushState(null, '', '/admin/resources/articles')
  window.dispatchEvent(new window.PopStateEvent('popstate'))
  await sleep(250)
  assert.ok(app.$('form') === null, 'the form is gone')
  assert.ok(removed.includes(added[0]), 'its listener went with it')
})

test('focus follows a moved tag to its new chip, also among tags stored twice', async () => {
  const fields = [field('id', { type: 'integer' }, { writable: false }), field('labels', { type: 'array', items: { type: 'string' } }, { kind: 'tags' })]
  const app = await mount('/resources/articles/records/1/edit', manifest({ fields }), (method, path) => (path.startsWith('/resources/articles/records/1') ? { body: record({ id: 1, labels: ['a', 'b', 'a'] }) } : incidental(method, path)))
  const chips = () => [...group(app, 'labels').querySelectorAll('[data-chip]')]
  const document = app.dom.window.document
  handle(chips()[0]).focus()
  await press(app, 'ArrowDown', handle(chips()[0]), { altKey: true })
  assert.deepEqual(chips().map((chip) => chip.textContent), ['b', 'a', 'a'])
  assert.ok(document.activeElement === handle(chips()[1]), 'the moved tag\'s handle, not the other "a"')
  await press(app, 'ArrowDown', handle(chips()[1]), { altKey: true })
  assert.deepEqual(chips().map((chip) => chip.textContent), ['b', 'a', 'a'])
  assert.ok(document.activeElement === handle(chips()[2]))
  await press(app, 'ArrowUp', handle(chips()[2]), { altKey: true })
  await press(app, 'ArrowUp', handle(chips()[1]), { altKey: true })
  assert.deepEqual(chips().map((chip) => chip.textContent), ['a', 'b', 'a'])
  assert.ok(document.activeElement === handle(chips()[0]))
})
