// SPA tests: reordering a list's rows by their handle, sorted by the position column.
import assert from 'node:assert/strict'
import { incidental, isCount, listBody, mount, sleep, test } from './harness.mjs'
import { field, manifest, moveItem, press, toastTexts } from './fixtures.mjs'

/** Chapters (slug `articles`): a title, a hidden book and a position, reorderable within the book. */
function chapters({ reorder = { column: 'position', within: 'book_id' }, sort = 'position', actor = {}, summary = undefined } = {}) {
  const schema = manifest({
    actor,
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true, sortable: true }),
      field('book_id', { type: ['integer', 'null'], title: 'Book' }, { show_in_list: false, filterable: true }),
      field('position', { type: 'integer' }, { show_in_list: true, sortable: true, ...(summary ? { summary } : {}) }),
    ],
  })
  Object.assign(schema.resources[0], { title_field: 'title', default_sort: sort, ...(reorder ? { reorder } : {}) })
  return schema
}

const ROWS = (book = [1, 1, 1]) => [
  { id: 1, title: 'Alpha', book_id: book[0], position: 1024 },
  { id: 2, title: 'Beta', book_id: book[1], position: 2048 },
  { id: 3, title: 'Gamma', book_id: book[2], position: 3072 },
]
const isList = (path) => /^\/resources\/articles(\?|$)/.test(path)
const titles = (app) => app.$$('main tbody[data-swap] > tr').map((row) => ['Alpha', 'Beta', 'Gamma'].find((title) => row.textContent.includes(title)))
const handles = (app) => app.$$('main tbody[data-swap] [aria-describedby=backroom-reorder-hint]')
const row = (app, index) => app.$$('main tbody[data-swap] > tr')[index]
const reply = (id) => ({ body: { id: String(id), version: 'v2', position: 512, moved: true, renumbered: 0 } })

/** The server: a move it accepts changes the order the next list read returns (`per` rows a page). */
function api({ rows = ROWS(), answer = reply, per = null } = {}) {
  let order = [...rows]
  return (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/reorder') {
      const answered = answer(body.id)
      if (answered.status) return answered
      const moving = order.find((row) => row.id === body.id)
      const rest = order.filter((row) => row !== moving)
      const at = 'after' in body
        ? (body.after === null ? 0 : rest.findIndex((row) => row.id === body.after) + 1)
        : (body.before === null ? rest.length : rest.findIndex((row) => row.id === body.before))
      order = [...rest.slice(0, at), moving, ...rest.slice(at)]
      return answered
    }
    if (method === 'GET' && isList(path) && !isCount(path)) {
      if (!per) return { body: listBody(order) }
      const page = Number(new URLSearchParams(path.split('?')[1] ?? '').get('page') ?? 1)
      return { body: listBody(order.slice((page - 1) * per, page * per), { page, per_page: per, total: order.length }) }
    }
    return incidental(method, path)
  }
}

test('a list sorted by its position moves a row from the handle\'s menu, at once, and asks the server relative to a neighbour', async () => {
  const app = await mount('/resources/articles', chapters(), api())
  assert.deepEqual(titles(app), ['Alpha', 'Beta', 'Gamma'])
  // The hidden partition column is still read.
  const list = app.calls.find((call) => call.method === 'GET' && isList(call.path))
  assert.match(decodeURIComponent(list.path), /fields=[^&]*book_id/)
  assert.equal(handles(app).length, 3)
  assert.equal(handles(app)[2].getAttribute('aria-label'), 'Move Gamma')
  await moveItem(app, row(app, 2), 'Move to top')
  assert.deepEqual(titles(app), ['Gamma', 'Alpha', 'Beta'], 'the new order shows before the reply')
  await sleep(60)
  assert.deepEqual(app.writes().at(-1).body, { id: 3, after: null })
  assert.equal(app.$('[data-announcer]').textContent, 'Moved Gamma to the top of the list.')
  await moveItem(app, row(app, 0), 'Move down')
  await sleep(60)
  assert.deepEqual(app.writes().at(-1).body, { id: 3, after: 1 })
  assert.deepEqual(titles(app), ['Alpha', 'Gamma', 'Beta'])
  await moveItem(app, row(app, 0), 'Move to bottom')
  await sleep(60)
  assert.deepEqual(app.writes().at(-1).body, { id: 1, before: null })
  assert.deepEqual(titles(app), ['Gamma', 'Beta', 'Alpha'])
  // A row that lands first is placed before the row below it.
  await moveItem(app, row(app, 1), 'Move up')
  await sleep(60)
  assert.deepEqual(app.writes().at(-1).body, { id: 2, before: 3 })
  assert.deepEqual(titles(app), ['Beta', 'Gamma', 'Alpha'])
})

test('no handle shows for another sort, in the trash, or without the ability; a mixed page says how to reorder', async () => {
  const other = await mount('/resources/articles?sort=title', chapters(), api())
  assert.equal(handles(other).length, 0)
  const descending = await mount('/resources/articles?sort=-position', chapters(), api())
  assert.equal(handles(descending).length, 0)
  const trash = await mount('/resources/articles?trashed=only', chapters(), api())
  assert.equal(handles(trash).length, 0)
  const none = await mount('/resources/articles', chapters({ reorder: null }), api())
  assert.equal(handles(none).length, 0)
  const mixed = await mount('/resources/articles', chapters(), api({ rows: ROWS([1, 2, 1]) }))
  assert.equal(handles(mixed).length, 0)
  assert.ok(mixed.$$('main p').some((p) => p.textContent === 'To reorder, filter or group by Book.'))
})

test('a refused move puts the rows back and says why', async () => {
  const app = await mount('/resources/articles', chapters(), api({
    answer: () => ({ status: 409, body: { error: { code: 'conflict', key: 'reorder.blocked', params: {}, message: 'Rows next to it can\'t be renumbered right now.' } } }),
  }))
  toastTexts(app)
  await moveItem(app, row(app, 2), 'Move to top')
  await sleep(80)
  assert.deepEqual(titles(app), ['Alpha', 'Beta', 'Gamma'])
  assert.ok(toastTexts(app).some((text) => /renumbered/.test(text)), toastTexts(app).join(' | '))
})

test('grouped by the partition, each group reorders apart: a move stops at its group edge and names only rows of its group', async () => {
  const schema = chapters()
  schema.resources[0].group_by = [{ field: 'book_id', units: [] }]
  const rows = [
    { id: 1, title: 'Alpha', book_id: 1, position: 1024 },
    { id: 2, title: 'Beta', book_id: 1, position: 2048 },
    { id: 3, title: 'Gamma', book_id: 2, position: 1024 },
    { id: 4, title: 'Delta', book_id: 2, position: 2048 },
  ]
  const groups = { by: 'book_id', unit: null, descending: false, items: [{ key: 1, from: 0, len: 2, count: 2 }, { key: 2, from: 2, len: 2, count: 2 }] }
  const app = await mount('/resources/articles?group_by=book_id', schema, (method, path) => {
    if (method === 'PATCH' && path === '/resources/articles/reorder') return reply(4)
    if (method === 'GET' && isList(path) && !isCount(path)) return { body: listBody(rows, { groups }) }
    return incidental(method, path)
  })
  const named = () => app.$$('main tbody[data-swap] > tr:not([data-group])').map((tr) => ['Alpha', 'Beta', 'Gamma', 'Delta'].find((title) => tr.textContent.includes(title)))
  assert.deepEqual(named(), ['Alpha', 'Beta', 'Gamma', 'Delta'])
  assert.equal(handles(app).length, 4)
  // Beta is the last row of its group: Alt+Down keeps it there and asks nothing.
  const before = app.writes().length
  await press(app, 'ArrowDown', handles(app)[1], { altKey: true })
  await sleep(60)
  assert.equal(app.writes().length, before)
  assert.deepEqual(named(), ['Alpha', 'Beta', 'Gamma', 'Delta'])
  // Delta becomes the first of its group: placed before Gamma, never after Beta.
  await press(app, 'ArrowUp', handles(app)[3], { altKey: true })
  await sleep(60)
  assert.deepEqual(app.writes().at(-1).body, { id: 4, before: 3 })
})

const NAMES = ['Alpha', 'Beta', 'Gamma', 'Delta', 'Epsilon', 'Zeta']
const SIX = NAMES.map((title, index) => ({ id: index + 1, title, book_id: 1, position: (index + 1) * 1024 }))
const shown = (app) => app.$$('main tbody[data-swap] > tr:not([data-group])').map((tr) => NAMES.find((title) => tr.textContent.includes(title)))
const focused = (app) => app.dom.window.document.activeElement

test('a page\'s edge row still moves to the top or the bottom of its list, and focus stays where the row was when it leaves the page', async () => {
  const second = await mount('/resources/articles?page=2', chapters(), api({ rows: SIX, per: 3 }))
  assert.deepEqual(shown(second), ['Delta', 'Epsilon', 'Zeta'])
  await moveItem(second, row(second, 0), 'Move to top')
  await sleep(80)
  assert.deepEqual(second.writes().at(-1)?.body, { id: 4, after: null })
  // Delta went to page 1: the row now first on page 2 has focus.
  assert.deepEqual(shown(second), ['Gamma', 'Epsilon', 'Zeta'])
  assert.ok(focused(second) === handles(second)[0], 'focus is on the handle now at Delta\'s place')

  const first = await mount('/resources/articles', chapters(), api({ rows: SIX, per: 3 }))
  assert.deepEqual(shown(first), ['Alpha', 'Beta', 'Gamma'])
  // The top of page 1 is the top of the list: the first row can't go higher, the last row can
  // still go to the bottom.
  const item = (label) => first.$$('[role=menuitem]').find((entry) => entry.textContent.trim() === label)
  await first.click(handles(first)[0])
  assert.equal(item('Move to top').getAttribute('aria-disabled'), 'true')
  await press(first, 'Escape')
  await first.click(handles(first)[2])
  assert.equal(item('Move to bottom').getAttribute('aria-disabled'), null)
  await press(first, 'Escape')
  await moveItem(first, row(first, 2), 'Move to bottom')
  await sleep(80)
  assert.deepEqual(first.writes().at(-1)?.body, { id: 3, before: null })
  assert.deepEqual(shown(first), ['Alpha', 'Beta', 'Delta'])
})

test('a page\'s only row moved to another page leaves focus on the table', async () => {
  // Page 2 holds Delta alone; once it moves (and another row went meanwhile) page 2 is empty.
  let order = SIX.slice(0, 4)
  const app = await mount('/resources/articles?page=2', chapters(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/reorder') {
      order = [order[3], order[0], order[1]]
      return reply(body.id)
    }
    if (method === 'GET' && isList(path) && !isCount(path)) {
      const page = Number(new URLSearchParams(path.split('?')[1] ?? '').get('page') ?? 1)
      return { body: listBody(order.slice((page - 1) * 3, page * 3), { page, per_page: 3, total: order.length }) }
    }
    return incidental(method, path)
  })
  assert.deepEqual(shown(app), ['Delta'])
  await moveItem(app, row(app, 0), 'Move to top')
  await sleep(80)
  assert.deepEqual(app.writes().at(-1)?.body, { id: 4, after: null })
  assert.deepEqual(shown(app), [])
  assert.ok(focused(app) === app.$('main table'), 'focus is on the table')
})

test('a grouped page\'s row that leaves the page leaves focus in its own group', async () => {
  // Page 2 of the list grouped by book: book 1 goes on from page 1, book 2 follows. Delta, book 1's
  // last row here, moves to the top of book 1 on page 1; a row deleted there meanwhile made room,
  // so book 1 has one row left on page 2.
  const schema = chapters()
  schema.resources[0].group_by = [{ field: 'book_id', units: [] }]
  const one = (title, id) => ({ id, title, book_id: 1, position: id * 1024 })
  const two = (title, id) => ({ id, title, book_id: 2, position: id * 1024 })
  let moved = false
  const app = await mount('/resources/articles?group_by=book_id&page=2', schema, (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/reorder') {
      moved = true
      return reply(body.id)
    }
    if (method === 'GET' && isList(path) && !isCount(path)) {
      const rows = moved ? [one('Gamma', 3), two('Epsilon', 5), two('Zeta', 6), two('Eta', 7)] : [one('Gamma', 3), one('Delta', 4), two('Epsilon', 5), two('Zeta', 6)]
      const first = moved ? 1 : 2
      const groups = { by: 'book_id', unit: null, descending: false, items: [{ key: 1, from: 0, len: first, count: 4 }, { key: 2, from: first, len: 4 - first, count: 3 }] }
      return { body: listBody(rows, { page: 2, per_page: 4, total: 10, groups }) }
    }
    return incidental(method, path)
  })
  const names = () => app.$$('main tbody[data-swap] > tr:not([data-group])').map((tr) => ['Gamma', 'Delta', 'Epsilon', 'Zeta', 'Eta'].find((title) => tr.textContent.includes(title)))
  assert.deepEqual(names(), ['Gamma', 'Delta', 'Epsilon', 'Zeta'])
  await moveItem(app, app.$$('main tbody[data-swap] > tr:not([data-group])')[1], 'Move to top')
  await sleep(80)
  assert.deepEqual(app.writes().at(-1)?.body, { id: 4, after: null })
  assert.deepEqual(names(), ['Gamma', 'Epsilon', 'Zeta', 'Eta'])
  assert.ok(focused(app) === handles(app)[0], `focus on ${focused(app)?.getAttribute?.('aria-label')}`)
})

test('a refused move gives focus back to the row\'s handle where it was', async () => {
  const app = await mount('/resources/articles', chapters(), api({
    answer: () => ({ status: 409, delay: 400, body: { error: { code: 'conflict', key: 'reorder.blocked', params: {}, message: 'Rows next to it can\'t be renumbered right now.' } } }),
  }))
  await moveItem(app, row(app, 2), 'Move to top')
  // A browser drops focus when the row's node moves back; jsdom keeps it, so drop it here.
  assert.equal(titles(app)[0], 'Gamma', 'the reply is still on its way')
  focused(app)?.blur?.()
  await sleep(600)
  assert.deepEqual(titles(app), ['Alpha', 'Beta', 'Gamma'])
  assert.ok(focused(app) === handles(app)[2], `focus on ${focused(app)?.getAttribute?.('aria-label')}`)
})

test('a drag counts only the rows of its own group, not a collapsed group\'s', async () => {
  const schema = chapters()
  schema.resources[0].group_by = [{ field: 'book_id', units: [] }]
  const rows = [
    { id: 1, title: 'Alpha', book_id: 1, position: 1024 },
    { id: 2, title: 'Beta', book_id: 1, position: 2048 },
    { id: 3, title: 'Gamma', book_id: 2, position: 1024 },
    { id: 4, title: 'Delta', book_id: 2, position: 2048 },
  ]
  const groups = { by: 'book_id', unit: null, descending: false, items: [{ key: 1, from: 0, len: 2, count: 2 }, { key: 2, from: 2, len: 2, count: 2 }] }
  const app = await mount('/resources/articles?group_by=book_id', schema, (method, path) => {
    if (method === 'PATCH' && path === '/resources/articles/reorder') return reply(2)
    if (method === 'GET' && isList(path) && !isCount(path)) return { body: listBody(rows, { groups }) }
    return incidental(method, path)
  })
  await app.click(app.$$('main tbody tr[data-group] button')[1])
  const trs = app.$$('main tbody[data-swap] > tr:not([data-group])')
  assert.ok(trs[2].hidden && trs[3].hidden, 'the second group is collapsed')
  const none = { top: 0, bottom: 0, height: 0, left: 0, right: 0, width: 0, x: 0, y: 0 }
  trs.forEach((tr, index) => {
    tr.getBoundingClientRect = () => (tr.hidden ? none : { top: index * 44, bottom: index * 44 + 44, height: 44, left: 0, right: 600, width: 600, x: 0, y: index * 44 })
  })
  const pointer = (target, type, clientY) => target.dispatchEvent(new app.dom.window.MouseEvent(type, { bubbles: true, cancelable: true, clientX: 10, clientY, button: 0 }))
  // Beta dragged above Alpha's middle.
  const grip = handles(app)[1]
  pointer(grip, 'pointerdown', 66)
  pointer(grip, 'pointermove', 10)
  pointer(grip, 'pointerup', 10)
  await sleep(60)
  assert.deepEqual(app.writes().at(-1)?.body, { id: 2, before: 1 })
})

test('the handle column is there only when a row has a handle, counts in the table\'s width, and marks its rows', async () => {
  // Each mount closes the window before it: measure as we go.
  const measure = (app) => ({
    cols: app.$$('main colgroup col').length,
    heads: app.$$('main thead th').length,
    width: Number.parseFloat(app.$('main table').style.minWidth),
    marked: row(app, 0).className.includes('data-[drop]:ring-2'),
  })
  const sorted = measure(await mount('/resources/articles?sort=title', chapters(), api()))
  const mixed = measure(await mount('/resources/articles', chapters(), api({ rows: ROWS([1, 2, 1]) })))
  assert.deepEqual(mixed, sorted, 'no handle column when every run is mixed')
  assert.equal(sorted.marked, false)
  const moving = measure(await mount('/resources/articles', chapters(), api()))
  assert.equal(moving.cols, sorted.cols + 1)
  assert.equal(moving.heads, sorted.heads + 1)
  assert.equal(moving.width - sorted.width, 2.25)
  assert.equal(moving.marked, true, 'a row with a handle is a reorder item')
})

test('the totals row header spans the handle column too', async () => {
  const totals = (method, call, body) => {
    if (isCount(call)) return { body: { total: 3, exact: true, summaries: { position: { op: 'sum', value: 6144 } } } }
    return api()(method, call, body)
  }
  // Each mount closes the window before it: measure as we go.
  const measure = async (path) => {
    const app = await mount(path, chapters({ summary: 'sum' }), totals)
    await sleep(60)
    return {
      span: app.$('main tfoot th[scope=row]')?.colSpan,
      cells: [...app.$('main tfoot tr').children].reduce((sum, cell) => sum + (cell.colSpan || 1), 0),
      heads: app.$$('main thead th').length,
    }
  }
  const sorted = await measure('/resources/articles?sort=title')
  const moving = await measure('/resources/articles')
  // The row header spans the columns before `position`, the handle's among them.
  assert.equal(moving.span, sorted.span + 1)
  assert.equal(sorted.cells, sorted.heads)
  assert.equal(moving.cells, moving.heads, 'the totals row lines up with the header')
})

test('a read-only view-as session shows no handle', async () => {
  const viewing = { impersonated_by: { id: 'user:2', name: 'Lena' }, impersonation: { read_only: true, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } }
  const app = await mount('/resources/articles', chapters({ actor: viewing }), api())
  assert.deepEqual(titles(app), ['Alpha', 'Beta', 'Gamma'])
  assert.equal(handles(app).length, 0)
  assert.ok(!app.$$('main p').some((p) => p.textContent.startsWith('To reorder')))
})
