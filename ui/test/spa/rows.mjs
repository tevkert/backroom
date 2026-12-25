// SPA tests: what each row offers (live `row_actions`), row buttons, one-click actions, cells edited
// in place, sheet actions and colors.
import assert from 'node:assert/strict'
import { incidental, mount, record, sleep, test } from './harness.mjs'
import { actionEntry, awaiting, completed, dialogButton, field, go, keydown, manifest, ruBootstrap, ruCatalog, toastTexts, waitFor, written } from './fixtures.mjs'

/** Three tasks: a draft, an active one, and one the actor can't act on. */
const rows = () => [
  { id: 1, title: 'Draft task', status: 'draft', featured: false, color: '#1a2b3c' },
  { id: 2, title: 'Active task', status: 'active', featured: true, color: 'red' },
  { id: 3, title: 'Other task', status: 'done', featured: null, color: null },
]

/** What each row offers: Publish or Unpublish (one of them), Archive (refused on row 2), Reopen (refused, hidden). */
const offers = () => ({
  1: { publish: null, unpublish: 'Not published yet.', archive: null, reopen: 'Not archived.' },
  2: { publish: 'Already published.', unpublish: null, archive: 'Locked by policy.' },
  3: {},
})

const versions = () => ({ 1: 'v1', 2: 'v1', 3: 'v1' })

/**
 * The tasks (slug `articles`): an editable status enum and featured flag, a color, two instant
 * actions shown as row buttons with Edit, a dialog action and a sheet action that hides refusals.
 */
function tasks({ buttons = ['publish', 'unpublish', '@edit'], writable = true, actor = {} } = {}) {
  const schema = manifest({
    actor,
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { show_in_list: true }),
      field('status', { type: 'string', enum: ['draft', 'active', 'done'] }, { show_in_list: true, editable_on_index: true, writable_on_update: writable }),
      field('featured', { type: ['boolean', 'null'] }, { show_in_list: true, editable_on_index: true, writable_on_update: writable }),
      field('color', { type: ['string', 'null'], pattern: '^#[0-9a-fA-F]{6}$' }, { show_in_list: true, display: { type: 'color' } }),
    ],
  })
  Object.assign(schema.resources[0], {
    title_field: 'title',
    // Each place one item, or alternatives (an array).
    row_buttons: buttons.map((item) => (Array.isArray(item) ? item : [item])),
    actions: [
      actionEntry({ name: 'publish', label: 'Publish', instant: true }),
      actionEntry({ name: 'unpublish', label: 'Unpublish', instant: true, placement: ['row', 'detail'] }),
      actionEntry({ name: 'archive', label: 'Archive', placement: ['row', 'detail'], sheet: true, input_schema: { type: 'object', properties: { note: { type: 'string', title: 'Note' } } } }),
      actionEntry({ name: 'reopen', label: 'Reopen', placement: ['row', 'detail'], hide_when_refused: true }),
    ],
  })
  return schema
}

/** A list reply: the rows, what each offers, and their versions. */
const listOf = (extra = {}) => ({ body: { data: rows(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, row_actions: offers(), versions: versions(), ...extra } })
const isList = (path) => /^\/resources\/articles(\?|$)/.test(path)
const listReads = (app) => app.calls.filter((call) => call.method === 'GET' && isList(call.path)).length
const row = (app, index) => app.$$('main tbody tr')[index]
const slots = (tr) => [...tr.querySelectorAll('[data-row-button]')]
const menuItems = (app) => app.$$('[role=menu] [role=menuitem], [role=menu] [role=menuitemradio]')
const openRowMenu = (app, index) => app.click(row(app, index).querySelector('button[aria-label="Open row menu"]'))
const closeMenu = async (app) => {
  app.dom.window.document.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
  await sleep(20)
}
/** The menu's items as `label` (a disabled one `label (disabled: hint)`), separators as `|`. */
const menuShape = (app) => [...app.$('[role=menu]').children].map((child) => {
  if (child.getAttribute('role') === 'separator') return '|'
  const label = child.querySelector('span span')?.textContent ?? child.textContent
  return child.getAttribute('aria-disabled') === 'true' ? `${label} (disabled: ${child.getAttribute('aria-description')})` : label
})
const narrow = (window) => { window.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) }

test('the list asks for row_actions and versions in one request the preload and the page share', async () => {
  const app = await mount('/', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  go(app, 'Articles')
  await sleep(300)
  const lists = app.calls.filter((call) => isList(call.path))
  assert.equal(lists.length, 1, lists.map((call) => call.path).join(' | '))
  assert.match(lists[0].path, /[?&]with=row_actions(&|$)/)
  assert.match(lists[0].path, /[?&]versions=1(&|$)/)
})

test('a row menu offers what its row names: runnable, disabled with the reason, or left out', async () => {
  const app = await mount('/resources/articles', tasks({ buttons: [] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['View', 'Edit', '|', 'Publish', 'Unpublish (disabled: Not published yet.)', 'Archive', '|', 'Delete'], 'Reopen hides its refusal')
  await closeMenu(app)
  await openRowMenu(app, 1)
  assert.deepEqual(menuShape(app), ['View', 'Edit', '|', 'Publish (disabled: Already published.)', 'Unpublish', 'Archive (disabled: Locked by policy.)', '|', 'Delete'])
  // A disabled item stays in the arrow keys' order and shows its reason; choosing it does nothing.
  const archive = menuItems(app).find((item) => item.textContent.startsWith('Archive'))
  assert.equal(archive.disabled, false, 'not natively disabled')
  assert.match(archive.textContent, /Locked by policy\./)
  const menu = app.$('[role=menu]')
  for (let step = 0; step < 6 && app.dom.window.document.activeElement !== archive; step++) await keydown(app.dom.window, menu, 'ArrowDown')
  assert.ok(app.dom.window.document.activeElement === archive, 'the arrow keys reach the disabled item')
  await app.click(archive)
  assert.ok(app.$('[role=dialog]') === null, 'choosing a disabled item opens nothing')
  await closeMenu(app)
  // A row the list names no action on offers none (nothing is assumed allowed).
  await openRowMenu(app, 2)
  assert.deepEqual(menuShape(app), ['View', 'Edit', '|', 'Delete'])
})

test('the record page disables a refused action with its reason and leaves out a hidden one', async () => {
  const schema = tasks()
  schema.resources[0].actions[0].primary = true
  const app = await mount('/resources/articles/records/2', schema, (method, path) =>
    path === '/resources/articles/records/2' ? { body: record(rows()[1], { actions: { publish: 'Already published.', unpublish: null, archive: 'Locked by policy.', reopen: 'Not archived.' } }) } : incidental(method, path))
  const publish = app.button('Publish')
  assert.equal(publish.disabled, true)
  assert.equal(publish.getAttribute('title'), 'Already published.')
  await app.click(app.$('button[aria-label="More"]'))
  assert.deepEqual(menuShape(app), ['Unpublish', 'Archive (disabled: Locked by policy.)', '|', 'Delete'])
})

test('row buttons keep one slot per item on every row, refused ones empty, and leave the menu', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  const shape = (index) => slots(row(app, index)).map((slot) => [slot.dataset.rowButton, slot.textContent, slot.getAttribute('aria-hidden')])
  assert.deepEqual(shape(0), [['publish', 'Publish', null], ['unpublish', '', 'true'], ['@edit', 'Edit', null]])
  assert.deepEqual(shape(1), [['publish', '', 'true'], ['unpublish', 'Unpublish', null], ['@edit', 'Edit', null]])
  assert.deepEqual(shape(2), [['publish', '', 'true'], ['unpublish', '', 'true'], ['@edit', 'Edit', null]])
  // Every row's slots are the same widths, so a button sits in the same place on each row.
  const widths = (index) => slots(row(app, index)).map((slot) => slot.style.width)
  assert.deepEqual(widths(0), widths(1))
  assert.deepEqual(widths(1), widths(2))
  // The actions column is sized for the slots and its "⋯".
  const columns = app.$$('main colgroup col')
  const actions = parseFloat(columns.at(-1).style.width)
  const sum = widths(0).reduce((total, width) => total + parseFloat(width) + 0.25, 3)
  assert.equal(actions, sum)
  assert.ok(actions > 3)
  // The menu leaves out what the row shows as buttons, but lists a refused one with its reason.
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['View', '|', 'Unpublish (disabled: Not published yet.)', 'Archive', '|', 'Delete'])
  await closeMenu(app)
  await openRowMenu(app, 2)
  assert.deepEqual(menuShape(app), ['View', '|', 'Delete'], 'a row that offers nothing lists nothing more')
})

test('a row whose menu would be empty has no "⋯"', async () => {
  const schema = tasks({ buttons: ['@view'] })
  schema.resources[0].abilities = { ...schema.resources[0].abilities, update: false, delete: false }
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? listOf({ row_actions: { 1: {}, 2: {}, 3: {} } }) : incidental(method, path)))
  assert.ok(row(app, 0).querySelector('button[aria-label="Open row menu"]') === null)
  assert.equal(slots(row(app, 0))[0].textContent, 'View')
})

test('below 40rem the row buttons lead the row menu instead of taking slots', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: narrow })
  assert.equal(app.$$('[data-row-button]').length, 0)
  assert.equal(app.$$('main colgroup col').at(-1).style.width, '3rem')
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['Publish', 'Unpublish (disabled: Not published yet.)', 'Edit', '|', 'View', '|', 'Archive', '|', 'Delete'])
})

test('list polish: a place shows the first of its alternatives a row offers, and its alternative stays out of the menu', async () => {
  const app = await mount('/resources/articles', tasks({ buttons: [['publish', 'unpublish'], '@edit'] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  const shape = (index) => slots(row(app, index)).map((slot) => [slot.dataset.rowButton, slot.dataset.rowItem ?? null, slot.textContent])
  const place = 'publish\u001funpublish'
  assert.deepEqual(shape(0), [[place, 'publish', 'Publish'], ['@edit', '@edit', 'Edit']])
  assert.deepEqual(shape(1), [[place, 'unpublish', 'Unpublish'], ['@edit', '@edit', 'Edit']])
  assert.deepEqual(shape(2), [[place, null, ''], ['@edit', '@edit', 'Edit']])
  // One width for the place on every row: its widest alternative.
  assert.equal(slots(row(app, 0))[0].style.width, slots(row(app, 1))[0].style.width)
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['View', '|', 'Archive', '|', 'Delete'], "Unpublish is the place's other button, not a refused menu item")
})

test('list polish: a place no row on the page uses takes no room', async () => {
  const app = await mount('/resources/articles', tasks({ buttons: ['publish', 'reopen', '@edit'] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  assert.deepEqual(slots(row(app, 0)).map((slot) => slot.dataset.rowButton), ['publish', '@edit'], 'Reopen is hidden on every row')
  const sum = slots(row(app, 0)).reduce((total, slot) => total + parseFloat(slot.style.width) + 0.25, 3)
  assert.equal(parseFloat(app.$$('main colgroup col').at(-1).style.width), sum)
})

/** The tasks with Publish drawn as a pencil, Archive as a trash can, and the buttons in `look`. */
function iconTasks(look) {
  const schema = tasks({ buttons: ['publish', '@edit', '@view'] })
  const resource = schema.resources[0]
  resource.row_button_look = look
  resource.actions.find((candidate) => candidate.name === 'publish').icon = 'pencil'
  resource.actions.find((candidate) => candidate.name === 'archive').icon = 'trash'
  return schema
}
const drawn = (element) => element?.querySelector('svg')?.innerHTML ?? null
const slotOf = (app, index, item) => slots(row(app, index)).find((slot) => slot.dataset.rowButton === item).firstElementChild

test('list polish: row buttons drawn as icons alone are named for assistive tech and the pointer', async () => {
  const app = await mount('/resources/articles', iconTasks('icon'), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  for (const [item, label] of [['publish', 'Publish'], ['@edit', 'Edit'], ['@view', 'View']]) {
    const button = slotOf(app, 0, item)
    assert.equal(button.textContent, '', `${item} shows no text`)
    assert.equal(button.getAttribute('aria-label'), label)
    assert.equal(button.getAttribute('title'), label)
    assert.ok(drawn(button), `${item} has its icon`)
  }
  assert.equal(drawn(slotOf(app, 0, 'publish')), drawn(slotOf(app, 0, '@edit')), 'the action draws the icon it names (a pencil, as Edit)')
  assert.notEqual(drawn(slotOf(app, 0, '@view')), drawn(slotOf(app, 0, '@edit')), 'View has its own icon')
  // Icon buttons are narrow, so the place is too.
  assert.ok(parseFloat(slots(row(app, 0))[0].style.width) <= 2, slots(row(app, 0))[0].style.width)
})

test('list polish: row buttons with icons keep their text, and plain ones draw none', async () => {
  const both = await mount('/resources/articles', iconTasks('icon_and_text'), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  const publish = slotOf(both, 0, 'publish')
  assert.equal(publish.textContent, 'Publish')
  assert.ok(drawn(publish))
  assert.equal(publish.getAttribute('aria-label'), null)
  const plain = await mount('/resources/articles', iconTasks('text'), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  assert.equal(slotOf(plain, 0, 'publish').textContent, 'Publish')
  assert.equal(drawn(slotOf(plain, 0, 'publish')), null)
})

test('list polish: the row menu draws the icon an action names, and a bolt for one that names none', async () => {
  const schema = iconTasks('text')
  schema.resources[0].row_buttons = []
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  await openRowMenu(app, 0)
  const item = (label) => menuItems(app).find((candidate) => candidate.textContent.startsWith(label))
  assert.equal(drawn(item('Archive')), drawn(item('Delete')), 'Archive names the trash can')
  assert.equal(drawn(item('Publish')), drawn(item('Edit')), 'Publish names the pencil')
  assert.notEqual(drawn(item('Unpublish')), drawn(item('Archive')), 'Unpublish names none and keeps the bolt')
})

test('list polish: a row whose menu would only say View has no "⋯"', async () => {
  const schema = tasks({ buttons: [] })
  schema.resources[0].abilities = { ...schema.resources[0].abilities, update: false, delete: false }
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? listOf({ row_actions: { 1: {}, 2: {}, 3: {} } }) : incidental(method, path)))
  assert.ok(row(app, 0).querySelector('button[aria-label="Open row menu"]') === null, 'a click on the row already opens it')
  assert.ok(row(app, 0).querySelector('td:last-child [aria-hidden=true]'), 'the column keeps its width')
})

/** A list box `px` wide, so the columns and the row buttons must share it. */
const boxed = (px, media) => (window) => {
  Object.defineProperty(window.HTMLElement.prototype, 'clientWidth', { configurable: true, get() { return this.classList?.contains('overflow-x-auto') ? px : 0 } })
  if (media) window.matchMedia = (query) => ({ matches: media(query), addEventListener() {}, removeEventListener() {} })
}

test('list polish: on a crowded list with a hovering pointer the row buttons wait for the row, beside a pinned "⋯"', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: boxed(400) })
  assert.equal(app.$$('main colgroup col').at(-1).style.width, '3rem', 'the actions column is just the menu')
  for (const tr of app.$$('main tbody tr')) {
    assert.match(tr.className, /(^| )group( |$)/)
    const cell = tr.querySelector('td:last-child')
    assert.ok(cell.querySelector('button[aria-label="Open row menu"]'), 'the menu is always there')
    const hover = cell.querySelector('[data-row-buttons=hover]')
    assert.ok(hover, 'the buttons wait in their own box')
    assert.match(hover.className, /(^| )opacity-0( |$)/)
    assert.match(hover.className, /group-hover:opacity-100/)
    assert.match(hover.className, /group-has-\[:focus-visible\]:opacity-100/)
    assert.match(hover.className, /group-has-\[\[aria-expanded=true\]\]:opacity-100/)
    assert.doesNotMatch(hover.className, /focus-within/, 'a click leaves the focus behind; only the keyboard\'s keeps them out')
    assert.match(cell.className, /(^| )relative( |$)/, 'the box sits against the cell')
  }
  assert.deepEqual(slots(row(app, 0)).map((slot) => slot.textContent), ['Publish', '', 'Edit'], 'the slots keep their places')
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['View', '|', 'Unpublish (disabled: Not published yet.)', 'Archive', '|', 'Delete'], 'the menu still leaves the buttons out')
})

/**
 * Whether the hover box shows, read from its own classes the way the stylesheet would: the row
 * hovered, a focus the keyboard put inside it (`:focus-visible`, which jsdom doesn't tell apart from
 * a click's focus, hence `keyboard`), or a menu in it that is open. A condition the box gains that
 * this doesn't know fails the test, so it is taught the new one.
 */
function hoverBoxShows(tr, { hovered, keyboard }) {
  const box = tr.querySelector('[data-row-buttons=hover]')
  const inside = tr.contains(tr.ownerDocument.activeElement)
  return box.className.split(/\s+/).filter((name) => name.endsWith(':opacity-100')).some((name) => {
    const when = name.slice(0, -':opacity-100'.length)
    if (when === 'group-hover') return hovered
    if (when === 'group-focus-within') return inside
    if (when === 'group-has-[:focus-visible]') return keyboard && inside
    if (when === 'group-has-[[aria-expanded=true]]') return tr.querySelector('[aria-expanded=true]') !== null
    throw new Error(`the hover box shows on ${when}, which this test doesn't read`)
  })
}

test('list polish: a row\'s hover buttons stay while its menu is open, and go with the pointer once a click closes it', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: boxed(400) })
  const first = row(app, 0)
  const trigger = first.querySelector('button[aria-label="Open row menu"]')
  assert.ok(!hoverBoxShows(first, { hovered: false, keyboard: false }), 'hidden until the row is hovered')
  assert.ok(hoverBoxShows(first, { hovered: true, keyboard: false }))
  // A click focuses the "⋯" (a pointer's focus) and opens its menu.
  trigger.focus()
  await app.click(trigger)
  assert.ok(app.$('[role=menu]') !== null, 'the menu is open')
  assert.ok(hoverBoxShows(first, { hovered: false, keyboard: false }), 'the buttons stay beside the open menu, wherever the pointer is')
  // A second click closes it; the focus stays on the "⋯".
  trigger.focus()
  await app.click(trigger)
  assert.ok(app.$('[role=menu]') === null, 'the menu is closed')
  assert.ok(app.dom.window.document.activeElement === trigger, 'the "⋯" keeps the focus')
  assert.ok(!hoverBoxShows(first, { hovered: false, keyboard: false }), 'the pointer has moved to another row: the buttons go')
  assert.ok(!hoverBoxShows(row(app, 1), { hovered: false, keyboard: false }))
  // Tabbing in is the keyboard's focus: the row's buttons show.
  first.querySelector('[data-row-buttons=hover] button').focus()
  assert.ok(hoverBoxShows(first, { hovered: false, keyboard: true }), 'the keyboard still shows them')
})

test('list polish: on a crowded list a row with no button to show covers none of its columns', async () => {
  const app = await mount('/resources/articles', tasks({ buttons: ['publish', 'unpublish'] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: boxed(300) })
  assert.ok(row(app, 0).querySelector('[data-row-buttons=hover]'), 'a row with Publish has its box')
  assert.ok(!row(app, 2).querySelector('[data-row-buttons=hover]'), 'a row that offers neither has none')
})

test('list polish: a list with room keeps its row buttons in the actions column', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: boxed(2400) })
  assert.ok(!app.$('[data-row-buttons=hover]'))
  assert.ok(parseFloat(app.$$('main colgroup col').at(-1).style.width) > 3)
})

test('list polish: on a crowded touch screen the row buttons lead the row menu', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)), { before: boxed(400, (query) => !/hover/.test(query)) })
  assert.equal(app.$$('[data-row-button]').length, 0)
  assert.equal(app.$$('main colgroup col').at(-1).style.width, '3rem')
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['Publish', 'Unpublish (disabled: Not published yet.)', 'Edit', '|', 'View', '|', 'Archive', '|', 'Delete'])
})

/** Mounts the tasks and answers Publish with `reply`; the list's next reads say row 1 can be unpublished. */
async function instantApp(reply, options = {}) {
  let published = false
  const app = await mount('/resources/articles', tasks(options.schema), (method, path, body) => {
    if (method === 'POST' && path === '/resources/articles/actions/publish') {
      published = true
      return { delay: 300, ...reply(body) }
    }
    if (isList(path)) return listOf(published ? { row_actions: { ...offers(), 1: { publish: 'Already published.', unpublish: null, archive: null } } } : {})
    return incidental(method, path)
  })
  return app
}
const publishSlot = (app) => slots(row(app, 0)).find((slot) => slot.dataset.rowButton === 'publish').querySelector('button')
const posts = (app) => app.writes().filter((write) => write.path === '/resources/articles/actions/publish')

test('an instant row button runs once on a click, busy until the reply, then the row refreshes', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Published.' }) }))
  const reads = listReads(app)
  const button = publishSlot(app)
  button.click()
  await sleep(50)
  assert.ok(publishSlot(app) === button, 'the button stays the same element (focus stays on it)')
  assert.equal(button.getAttribute('aria-busy'), 'true')
  button.click()
  await sleep(50)
  assert.equal(posts(app).length, 1, 'a second click while it runs does nothing')
  const sent = posts(app)[0].body
  assert.deepEqual(sent.target_ids, ['1'])
  assert.deepEqual(sent.input, {})
  assert.deepEqual(sent.expected_versions, { 1: 'v1' })
  assert.equal(typeof sent.idempotency_key, 'string')
  assert.ok(sent.idempotency_key.length >= 16)
  assert.ok(app.$('[role=dialog]') === null, 'no dialog')
  await waitFor(() => listReads(app) > reads)
  await sleep(100)
  assert.ok(toastTexts(app).some((text) => /Published\./.test(text)))
  // No row of the page offers Publish any more, so its place is gone.
  assert.deepEqual(slots(row(app, 0)).map((slot) => slot.textContent), ['Unpublish', 'Edit'], 'Publish became Unpublish')
})

/** The tasks where `run` changes row 1 and the list's reads after it take `delay` ms (or answer `after`). */
async function slowRefresh(run, { delay = 400, after, reply = { message: 'Published.' }, schema } = {}) {
  let ran = false
  return mount('/resources/articles', schema ?? tasks(), (method, path) => {
    if (method === 'POST' && path === `/resources/articles/actions/${run}`) {
      ran = true
      return { body: completed(reply) }
    }
    if (isList(path)) return ran ? { ...(after ?? listOf({ row_actions: { ...offers(), 1: { publish: 'Already published.', unpublish: null, archive: null } } })), delay } : listOf()
    return incidental(method, path)
  })
}
const buttonIn = (app, index, name) => slots(row(app, index)).find((slot) => slot.dataset.rowButton === name)?.querySelector('button')

test('a one-click run is one busy state until the list shows what it left, and its toast comes with the row', async () => {
  const app = await slowRefresh('publish')
  const reads = listReads(app)
  publishSlot(app).click()
  assert.ok(await waitFor(() => listReads(app) > reads), 'the run answered and the list is read again')
  await sleep(200)
  const button = publishSlot(app)
  assert.equal(button.getAttribute('aria-busy'), 'true', 'still busy: the row on screen is the old one')
  assert.equal(button.disabled, true)
  button.click()
  assert.equal(posts(app).length, 1, 'the old button never takes a second click')
  assert.equal(row(app, 0).querySelector('button[aria-label="Open row menu"]').disabled, true, 'nor does the row\'s menu')
  assert.equal(row(app, 1).querySelector('button[aria-label="Open row menu"]').disabled, false, 'other rows stay usable')
  assert.ok(app.$('tbody[data-swap]').getAttribute('data-stale') === null, 'the other rows don\'t dim for it')
  assert.ok(!app.$('[data-list-status]').className.includes('stale-'), app.$('[data-list-status]').className)
  assert.deepEqual(toastTexts(app), [], 'nothing says it is done before the row shows it')
  assert.ok(await waitFor(() => buttonIn(app, 0, 'unpublish')))
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Published\./.test(text))))
  assert.equal(buttonIn(app, 0, 'unpublish').disabled, false)
  assert.ok(app.$('main [aria-busy="true"]') === null, 'and nothing is busy any more')
})

test('a one-click run lets its row go, and says it ran, when the list can\'t be read again', async () => {
  const app = await slowRefresh('publish', { delay: 50, after: { status: 500, body: { error: { code: 'internal', message: 'Down.' } } } })
  publishSlot(app).click()
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Published\./.test(text))))
  assert.ok(await waitFor(() => publishSlot(app).disabled === false && publishSlot(app).getAttribute('aria-busy') === null))
})

test('a one-click run whose list takes long is told anyway, its row still busy', async () => {
  const app = await slowRefresh('publish', { delay: 4500 })
  publishSlot(app).click()
  await sleep(2000)
  assert.deepEqual(toastTexts(app), [])
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Published\./.test(text)), 1500), 'after 3 s')
  assert.equal(publishSlot(app).disabled, true)
})

test('a one-click run is told on the page the person went to meanwhile', async () => {
  const app = await slowRefresh('publish', { delay: 2500 })
  const reads = listReads(app)
  publishSlot(app).click()
  assert.ok(await waitFor(() => listReads(app) > reads))
  go(app, 'Dashboard')
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Published\./.test(text)), 1500), 'without waiting for a list nobody reads')
})

test('an action\'s dialog stays busy until the list behind it shows what it left, then closes on its toast', async () => {
  const app = await slowRefresh('archive', { reply: { message: 'Archived.' }, after: listOf({ data: rows().map((each) => (each.id === 1 ? { ...each, title: 'Archived one' } : each)) }) })
  const reads = listReads(app)
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
  app.$('[role=dialog] button[type=submit]').click()
  assert.ok(await waitFor(() => listReads(app) > reads))
  await sleep(200)
  assert.ok(app.$('[role=dialog]'), 'still open: the row behind it is the old one')
  assert.deepEqual(toastTexts(app), [])
  assert.ok(await waitFor(() => app.$('[role=dialog]') === null))
  assert.match(row(app, 0).textContent, /Archived one/, 'the row is the new one as it closes')
  assert.ok(app.dom.window.document.activeElement === row(app, 0).querySelector('button[aria-label="Open row menu"]'), 'and its menu, free again, has the focus back')
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Archived\./.test(text))))
})

/** Runs Archive on row 1 from its dialog, on a list whose reads after it take `delay` ms. */
async function archiveSlowly(delay) {
  const app = await slowRefresh('archive', { delay, reply: { message: 'Archived.' }, after: listOf() })
  const reads = listReads(app)
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
  app.$('[role=dialog] button[type=submit]').click()
  assert.ok(await waitFor(() => listReads(app) > reads))
  return app
}
const rowMenu = (app, index) => row(app, index).querySelector('button[aria-label="Open row menu"]')

test('an action\'s dialog closes after 3 s of a slow list, and its row still waits', async () => {
  const app = await archiveSlowly(4500)
  assert.ok(await waitFor(() => app.$('[role=dialog]') === null, 3500))
  assert.ok(toastTexts(app).some((text) => /Archived\./.test(text)), 'it is told')
  assert.equal(rowMenu(app, 0).disabled, true, 'the row on screen is the old one')
  assert.equal(rowMenu(app, 1).disabled, false)
  assert.ok(await waitFor(() => !rowMenu(app, 0).disabled))
})

test('a dialog dismissed while the list is read again leaves its row waiting and a new selection alone', async () => {
  const app = await archiveSlowly(900)
  await closeMenu(app)
  if (app.$('[role=dialog]')) app.$('[role=dialog] button[aria-label="Close"]').click()
  assert.ok(await waitFor(() => app.$('[role=dialog]') === null))
  assert.equal(rowMenu(app, 0).disabled, true)
  const box = row(app, 1).querySelector('input[type=checkbox]')
  box.click()
  assert.ok(await waitFor(() => !rowMenu(app, 0).disabled), 'free once the list lands')
  await sleep(50)
  assert.equal(row(app, 1).querySelector('input[type=checkbox]').checked, true, 'the selection made meanwhile stays')
  assert.ok(toastTexts(app).some((text) => /Archived\./.test(text)))
})

test('a dialog dismissed before its run answers holds its row all along, and tells it with the list', async () => {
  let ran = false
  const app = await mount('/resources/articles', tasks(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/archive') {
      ran = true
      return { body: completed({ message: 'Archived.' }), delay: 500 }
    }
    if (isList(path)) return { ...listOf(), delay: ran ? 500 : 0 }
    return incidental(method, path)
  })
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
  app.$('[role=dialog] button[type=submit]').click()
  await sleep(50)
  await closeMenu(app)
  assert.ok(app.$('[role=dialog]') === null)
  assert.equal(rowMenu(app, 0).disabled, true, 'the run is still on its way')
  assert.equal(publishSlot(app).disabled, true)
  assert.ok(app.dom.window.document.activeElement === app.$('main table'), 'its menu can\'t take the focus back, so the table does')
  row(app, 1).querySelector('input[type=checkbox]').click()
  await sleep(700)
  assert.equal(rowMenu(app, 0).disabled, true, 'and then the list')
  assert.deepEqual(toastTexts(app), [])
  assert.ok(await waitFor(() => !rowMenu(app, 0).disabled))
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Archived\./.test(text))))
  assert.equal(row(app, 1).querySelector('input[type=checkbox]').checked, true)
})

test('a dialog whose run fails frees its row', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => {
    if (method === 'POST') return { status: 409, body: { error: { code: 'conflict', message: 'Not now.' } }, delay: 200 }
    return isList(path) ? listOf() : incidental(method, path)
  })
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
  app.$('[role=dialog] button[type=submit]').click()
  await sleep(50)
  assert.equal(rowMenu(app, 0).disabled, true)
  assert.ok(await waitFor(() => !rowMenu(app, 0).disabled))
  assert.match(app.$('[role=dialog]').textContent, /Not now\./)
})

test('a busy row takes no second run from the bulk bar', async () => {
  const schema = tasks()
  schema.resources[0].actions[0].placement = ['bulk', 'row']
  const app = await slowRefresh('publish', { schema, delay: 600 })
  const reads = listReads(app)
  publishSlot(app).click()
  assert.ok(await waitFor(() => listReads(app) > reads))
  const box = (index) => row(app, index).querySelector('input[type=checkbox]')
  const bulk = () => [...app.$('[data-bulk]').querySelectorAll('button')].find((button) => button.textContent === 'Publish')
  await app.click(box(1))
  assert.equal(bulk().disabled, false, 'other rows can run')
  await app.click(box(0))
  assert.equal(bulk().disabled, true)
  assert.ok(await waitFor(() => !bulk().disabled), 'free with its row')
})

test('a queued one-click run holds no row for a list that is read for something else', async () => {
  let slow = false
  const app = await mount('/resources/articles', tasks(), (method, path) => {
    if (method === 'POST') return { status: 202, body: { status: 'queued', run_id: 'r7', queued_at: new Date().toISOString() } }
    if (isList(path)) return { ...listOf(), delay: slow ? 1500 : 0 }
    return incidental(method, path)
  })
  slow = true
  app.dom.window.__backroomCache.afterWrite('articles')
  publishSlot(app).click()
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /View run/.test(text))))
  await sleep(50)
  assert.equal(publishSlot(app).disabled, false)
})

test('two runs of one dialog action on two rows, the first dismissed, are both told', async () => {
  let ran = false
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'POST' && path === '/resources/articles/actions/archive') {
      ran = true
      return { body: completed({ message: `Archived ${body.target_ids[0]}.` }), delay: 100 }
    }
    if (isList(path)) return { ...listOf({ row_actions: { 1: { archive: null }, 2: { archive: null }, 3: {} } }), delay: ran ? 700 : 0 }
    return incidental(method, path)
  })
  const archive = async (index) => {
    await openRowMenu(app, index)
    await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
    app.$('[role=dialog] button[type=submit]').click()
  }
  await archive(0)
  await sleep(30)
  await closeMenu(app)
  await sleep(150)
  await archive(1)
  const told = (id) => toastTexts(app).some((text) => text.includes(`Archived ${id}.`))
  assert.ok(await waitFor(() => told(1) && told(2)))
})

test('a queued run from a dialog holds no row for a list that is read for something else', async () => {
  let slow = false
  const app = await mount('/resources/articles', tasks(), (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/archive') return { status: 202, body: { status: 'queued', run_id: 'r7', queued_at: new Date().toISOString() } }
    if (isList(path)) return { ...listOf(), delay: slow ? 1500 : 0 }
    return incidental(method, path)
  })
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent.startsWith('Archive')))
  slow = true
  app.dom.window.__backroomCache.afterWrite('articles')
  app.$('[role=dialog] button[type=submit]').click()
  assert.ok(await waitFor(() => app.$('[role=dialog]') === null))
  await sleep(50)
  assert.equal(rowMenu(app, 0).disabled, false)
})

test('a record page\'s run lets go when a newer read lands, whatever became of the one it replaced', async () => {
  const schema = tasks()
  schema.resources[0].actions[1].primary = true
  const isRecord = (path) => /^\/resources\/articles\/records\/2(\?|$)/.test(path)
  let after = 0
  let ran = false
  const app = await mount('/resources/articles/records/2', schema, (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/unpublish') {
      ran = true
      return { body: completed({ message: 'Unpublished.' }) }
    }
    if (isRecord(path)) return { body: record(rows()[1], { actions: { publish: null, unpublish: null, archive: null } }), delay: ran && ++after === 1 ? 5000 : 50 }
    return incidental(method, path)
  })
  app.button('Unpublish').click()
  assert.ok(await waitFor(() => after === 1))
  await sleep(50)
  assert.equal(app.button('Unpublish').disabled, true)
  app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))
  assert.ok(await waitFor(() => !app.button('Unpublish').disabled, 1000))
  assert.ok(toastTexts(app).some((text) => /Unpublished\./.test(text)))
})

test('a record page\'s one-click run stays busy until the record is read again', async () => {
  const schema = tasks()
  schema.resources[0].actions[1].primary = true
  let ran = false
  const isRecord = (path) => /^\/resources\/articles\/records\/2(\?|$)/.test(path)
  const app = await mount('/resources/articles/records/2', schema, (method, path) => {
    if (method === 'POST' && path === '/resources/articles/actions/unpublish') {
      ran = true
      return { body: completed({ message: 'Unpublished.' }) }
    }
    if (isRecord(path)) return { body: record(rows()[1], { actions: ran ? { publish: null, unpublish: 'Not published yet.', archive: null } : { publish: 'Already published.', unpublish: null, archive: null } }), delay: ran ? 400 : 0 }
    return incidental(method, path)
  })
  const reads = () => app.calls.filter((call) => call.method === 'GET' && isRecord(call.path)).length
  const before = reads()
  app.button('Unpublish').click()
  assert.ok(await waitFor(() => reads() > before))
  await sleep(200)
  assert.equal(app.button('Unpublish').getAttribute('aria-busy'), 'true')
  assert.equal(app.$('button[aria-label="More"]').disabled, true, 'its menu waits too')
  assert.deepEqual(toastTexts(app), [])
  assert.ok(await waitFor(() => app.button('Unpublish').title === 'Not published yet.'))
  assert.ok(await waitFor(() => toastTexts(app).some((text) => /Unpublished\./.test(text))))
  assert.equal(app.$('button[aria-label="More"]').disabled, false)
})

test('an instant run from the row menu shows busy on the menu trigger, and each click has its own key', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Published.' }) }), { schema: { buttons: [] } })
  await openRowMenu(app, 0)
  const item = menuItems(app).find((each) => each.textContent === 'Publish')
  item.click()
  await sleep(50)
  assert.equal(row(app, 0).querySelector('button[aria-label="Open row menu"]').getAttribute('aria-busy'), 'true')
  await sleep(400)
  await openRowMenu(app, 0)
  assert.ok(menuItems(app).some((each) => each.textContent.startsWith('Unpublish')))
})

test('an instant run with a download opens its result in the dialog', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Exported.', download: { name: 'report.csv', url: '/files/report.csv' } }) }))
  await app.click(publishSlot(app))
  await sleep(300)
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog !== null)
  assert.match(dialog.textContent, /report\.csv/)
  assert.equal(posts(app).length, 1, 'the dialog shows the result; it never runs again')
})

test('an instant run with a link nothing follows by itself opens it in the dialog', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Published.', open: { href: '/shop/articles/1', external: false, spa: null } }) }))
  await app.click(publishSlot(app))
  await waitFor(() => app.$('[role=dialog]'))
  assert.ok(app.$('[role=dialog] a[href="/shop/articles/1"]'))
})

test('an instant run that lands after the panel changed says so', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Published.', download: { name: 'report.csv', url: '/files/report.csv' } }) }))
  publishSlot(app).click()
  await waitFor(() => posts(app).length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => toastTexts(app).some((text) => /Published\..*the rest of the result isn't shown/.test(text)))
  assert.ok(app.$('[role=dialog]') === null)
})

test('an instant run refused after the panel changed says why', async () => {
  const app = await instantApp(() => ({ status: 409, body: { error: { code: 'conflict', message: 'Not now.' } } }))
  publishSlot(app).click()
  await waitFor(() => posts(app).length)
  app.dom.window.__backroomCache.setRevision('"other"')
  await waitFor(() => toastTexts(app).some((text) => /Not now\./.test(text)))
})

test('an instant run sent for approval, or queued, says so in a toast', async () => {
  const approval = await instantApp(() => ({ status: 202, body: awaiting('a1') }))
  await approval.click(publishSlot(approval))
  await sleep(300)
  assert.ok(toastTexts(approval).some((text) => /Publish sent for approval/.test(text)), toastTexts(approval).join(' | '))
  const queued = await instantApp(() => ({ status: 202, body: { status: 'queued', run_id: 'r7', queued_at: new Date().toISOString() } }))
  await queued.click(publishSlot(queued))
  await sleep(300)
  assert.ok(toastTexts(queued).some((text) => /View run/.test(text)), toastTexts(queued).join(' | '))
})

test('a refused instant run says why and reads the list again; a read-only view-as refusal adds no second toast', async () => {
  const refused = await instantApp(() => ({ status: 403, body: { error: { code: 'forbidden', message: 'Not on this one.' } } }))
  const reads = listReads(refused)
  await refused.click(publishSlot(refused))
  await sleep(300)
  assert.ok(toastTexts(refused).some((text) => /Not on this one\./.test(text)), toastTexts(refused).join(' | '))
  assert.ok(listReads(refused) > reads)
  const readOnly = await instantApp(() => ({ status: 403, body: { error: { code: 'forbidden', key: 'impersonation.read_only', params: {}, message: 'Read-only.' } } }))
  await readOnly.click(publishSlot(readOnly))
  await sleep(300)
  assert.ok(!toastTexts(readOnly).some((text) => /The action failed/.test(text)), toastTexts(readOnly).join(' | '))
})

test('an instant action on a selection opens the dialog and waits for Run', async () => {
  const app = await instantApp(() => ({ body: completed({ message: 'Published.' }) }))
  for (const box of app.$$('tbody input[type=checkbox]').slice(0, 2)) box.click()
  await sleep(50)
  await app.click(app.$$('main button').find((button) => button.textContent === 'Publish' && !button.closest('[data-row-button]')))
  assert.ok(app.$('[role=dialog]') !== null)
  assert.equal(posts(app).length, 0)
})

/** Mounts the tasks with `patch(body, ifMatch, count)` answering each cell write. */
async function inlineApp(patch, options = {}) {
  let count = 0
  const app = await mount('/resources/articles', tasks(options), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return patch(body, ++count)
    if (isList(path)) return listOf()
    return incidental(method, path)
  })
  return app
}
const cell = (app, index, name) => row(app, index).querySelector(`[data-inline-edit=${name}]`)
const patches = (app) => app.writes().filter((write) => write.method === 'PATCH')
const ifMatch = (app) => app.headers.filter((entry) => entry.method === 'PATCH').map((entry) => entry.headers['If-Match'])

test('a switch writes one column through the update with If-Match, and a second edit carries the reply\'s version', async () => {
  const app = await inlineApp((body, count) => ({ delay: 200, body: written({ ...rows()[0], ...body }, { version: `v${count + 1}` }) }))
  const featured = cell(app, 0, 'featured')
  assert.equal(featured.getAttribute('role'), 'switch')
  assert.equal(featured.getAttribute('aria-checked'), 'false')
  featured.focus()
  featured.click()
  await sleep(50)
  assert.ok(cell(app, 0, 'featured') === featured && app.dom.window.document.activeElement === featured, 'the switch keeps its element and the focus')
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-checked'), 'true', 'the new value shows at once')
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-busy'), 'true')
  assert.equal(cell(app, 0, 'status').disabled, true, 'the row takes one write at a time')
  assert.equal(cell(app, 1, 'status').disabled, false, 'other rows stay usable')
  await sleep(300)
  assert.deepEqual(patches(app).map((write) => write.body), [{ featured: true }])
  // The list still says v1 (its read didn't move); the second edit sends what the first answered.
  await app.click(cell(app, 0, 'status'))
  const done = menuItems(app).find((item) => item.textContent === 'Done')
  await app.click(done)
  await sleep(300)
  assert.deepEqual(patches(app).map((write) => write.body), [{ featured: true }, { status: 'done' }])
  assert.deepEqual(ifMatch(app), ['"v1"', '"v2"'])
})

test('the enum cell is a radio menu: arrows only move, a click writes', async () => {
  const app = await inlineApp((body) => ({ body: written({ ...rows()[0], ...body }, { version: 'v2' }) }))
  await app.click(cell(app, 0, 'status'))
  const radios = app.$$('[role=menu] [role=menuitemradio]')
  assert.deepEqual(radios.map((item) => [item.textContent, item.getAttribute('aria-checked')]), [['Draft', 'true'], ['Active', 'false'], ['Done', 'false']])
  const menu = app.$('[role=menu]')
  await keydown(app.dom.window, menu, 'ArrowDown')
  await keydown(app.dom.window, menu, 'ArrowDown')
  await sleep(50)
  assert.equal(patches(app).length, 0, 'the arrow keys write nothing')
  await app.click(radios[1])
  assert.deepEqual(patches(app).map((write) => write.body), [{ status: 'active' }])
})

for (const [status, body, shows] of [
  [409, { error: { code: 'record_changed', message: 'Someone changed this record.' } }, /Someone changed this record\./],
  [422, { error: { code: 'validation_failed', message: 'Invalid.', fields: { featured: ['Not allowed today.'] } } }, /Not allowed today\./],
  [403, { error: { code: 'forbidden', message: 'You can\'t change this.' } }, /You can't change this\./],
]) {
  test(`a ${status} puts the cell back, says why and reads the list again`, async () => {
    const app = await inlineApp(() => ({ status, body }))
    const reads = listReads(app)
    cell(app, 0, 'featured').click()
    await sleep(300)
    assert.equal(cell(app, 0, 'featured').getAttribute('aria-checked'), 'false')
    assert.ok(toastTexts(app).some((text) => shows.test(text)), toastTexts(app).join(' | '))
    assert.ok(listReads(app) > reads)
  })
}

test('cells aren\'t edited in place without update access or in a read-only view-as session', async () => {
  const locked = await inlineApp(() => null, { writable: false })
  assert.equal(locked.$$('[data-inline-edit]').length, 0)
  const viewing = await mount('/resources/articles', tasks({ actor: { impersonated_by: { id: 'user:2', name: 'Lena' }, impersonation: { read_only: true, expires_at: new Date(Date.now() + 30 * 60_000).toISOString() } } }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  assert.equal(viewing.$$('[data-inline-edit]').length, 0)
  const plain = await inlineApp(() => null)
  assert.equal(plain.$$('[data-inline-edit]').length, 6)
})

test('a sheet action opens its form in the side sheet', async () => {
  const app = await mount('/resources/articles', tasks({ buttons: [] }), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  await openRowMenu(app, 0)
  await app.click(menuItems(app).find((item) => item.textContent === 'Archive'))
  const dialog = app.$('[role=dialog]')
  assert.ok(dialog !== null)
  assert.match(dialog.className, /h-full/)
  assert.ok(dialogButton(app, 'Cancel') !== undefined)
})

test('a color shows its swatch only when well formed, and its form clears to null', async () => {
  const list = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  const swatch = (index) => row(list, index).querySelector('[data-swatch]')
  assert.ok(swatch(0) !== null)
  assert.match(swatch(0).getAttribute('style'), /background-color/)
  assert.ok(swatch(1) === null, 'an ill-formed value has no swatch')
  assert.match(row(list, 1).textContent, /red/)

  const form = await mount('/resources/articles/records/1/edit', tasks(), (method, path, body) => {
    if (method === 'PATCH') return { body: written({ ...rows()[0], ...body }, { version: 'v2' }) }
    if (path === '/resources/articles/records/1') return { body: record(rows()[0]) }
    return incidental(method, path)
  })
  const picker = form.$('input[type=color]')
  const code = picker.parentElement.querySelector('input:not([type=color])')
  assert.equal(picker.value, '#1a2b3c')
  assert.equal(code.value, '#1a2b3c')
  await form.type(code, '')
  await form.submit()
  await sleep(200)
  const sent = form.writes().find((write) => write.method === 'PATCH')
  assert.ok(sent, JSON.stringify(form.writes()))
  assert.equal(sent.body.color, null)
})

test('Deleted rows offer their built-ins in the new shape, a refused one disabled with its reason', async () => {
  const schema = tasks({ buttons: ['publish'] })
  schema.resources[0].abilities = { ...schema.resources[0].abilities, soft_delete: true }
  schema.resources[0].list_query = { trashed: { enum: ['with', 'only'] } }
  schema.resources[0].actions.push(
    actionEntry({ name: '@restore', label: 'Restore', builtin: true }),
    actionEntry({ name: '@force_delete', label: 'Delete permanently', side_effect: 'destructive', builtin: true }),
  )
  const app = await mount('/resources/articles?trashed=only', schema, (method, path) =>
    isList(path) ? listOf({ trashed: [1, 2, 3], row_actions: { 1: { '@restore': null, '@force_delete': 'Kept for a year.' }, 2: {}, 3: {} } }) : incidental(method, path))
  assert.equal(app.$$('[data-row-button]').length, 0, 'no row buttons in Deleted')
  await openRowMenu(app, 0)
  assert.deepEqual(menuShape(app), ['View', '|', 'Restore', 'Delete permanently (disabled: Kept for a year.)'])
})

// ── Row regressions ─────────────────────────────────────────────────────────────────────────────

/**
 * Mounts the tasks with scripted cell writes and list reads: `patch(body, count)` answers the
 * `count`th write on row 1, `list(count)` the `count`th list read (the first is the page's own).
 */
async function scriptedApp({ patch, list = () => listOf(), schema = tasks(), options = {} }) {
  let patches = 0
  let lists = 0
  return mount('/resources/articles', schema, (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return patch(body, ++patches)
    if (isList(path)) return list(++lists)
    return incidental(method, path)
  }, options)
}
const answer = (body, version, delay = 0) => ({ delay, body: written({ ...rows()[0], ...body }, { version }) })
const pickIn = async (app, index, name, label) => {
  // Opens the menu and picks at once (no fixed delay a slow list read could land in).
  cell(app, index, name).click()
  await waitFor(() => menuItems(app).some((item) => item.textContent === label))
  menuItems(app).find((item) => item.textContent === label).click()
  await sleep(20)
}

test('an edit while the list is read again sends the version the last write answered', async () => {
  // Write 1 answers v2 and reads the list again (slowly, still v2); write 2 starts meanwhile and
  // answers v3 after that read lands; write 3 must send v3, not the v2 the list caught up to.
  const app = await scriptedApp({
    patch: (body, count) => answer(body, `v${count + 1}`, count === 2 ? 400 : 0),
    list: (count) => (count === 1 ? listOf() : { ...listOf({ versions: { ...versions(), 1: count === 2 ? 'v2' : 'v3' } }), delay: count === 2 ? 300 : 3000 }),
  })
  cell(app, 0, 'featured').click()
  // The write has answered once its list read starts.
  await waitFor(() => listReads(app) >= 2 && cell(app, 0, 'status').disabled === false)
  await pickIn(app, 0, 'status', 'Done')
  // Write 2 has answered once its own list read starts (the third).
  await waitFor(() => listReads(app) >= 3)
  await waitFor(() => cell(app, 0, 'featured').disabled === false)
  cell(app, 0, 'featured').click()
  await waitFor(() => ifMatch(app).length === 3)
  assert.deepEqual(ifMatch(app), ['"v1"', '"v2"', '"v3"'])
})

test('a row whose version is gone writes nothing, even from a menu opened before', async () => {
  const app = await scriptedApp({
    patch: (body) => answer(body, 'v2'),
    list: (count) => (count === 1 ? listOf() : listOf({ versions: { 2: 'v1', 3: 'v1' } })),
  })
  await app.click(cell(app, 0, 'status'))
  const active = menuItems(app).find((item) => item.textContent === 'Active')
  app.dom.window.__backroomCache.afterWrite('articles')
  await waitFor(() => cell(app, 0, 'status') === null)
  active.click()
  await sleep(100)
  assert.equal(patches(app).length, 0)
  assert.ok(cell(app, 0, 'status') === null, 'no control on a row without a version')
  assert.ok(cell(app, 1, 'status') !== null)
})

test('a written cell keeps its value while another cell of the row is written', async () => {
  const app = await scriptedApp({
    patch: (body, count) => answer(body, `v${count + 1}`, count === 2 ? 300 : 0),
    list: (count) => (count === 1 ? listOf() : { ...listOf(), delay: 3000 }),
  })
  cell(app, 0, 'featured').click()
  // The write has answered once its list read starts.
  await waitFor(() => listReads(app) >= 2 && cell(app, 0, 'status').disabled === false)
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-checked'), 'true')
  await pickIn(app, 0, 'status', 'Done')
  await sleep(50)
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-checked'), 'true', 'the first write still shows')
  assert.match(cell(app, 0, 'status').textContent, /Done/)
  await sleep(400)
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-checked'), 'true')
  assert.match(cell(app, 0, 'status').textContent, /Done/)
})

test('two quick clicks on a cell send one write', async () => {
  const app = await scriptedApp({ patch: (body) => answer(body, 'v2', 200) })
  const featured = cell(app, 0, 'featured')
  featured.click()
  featured.click()
  await sleep(400)
  assert.equal(patches(app).length, 1)
})

test('a cell write that answers after the identity changed frees its row', async () => {
  const app = await scriptedApp({ patch: (body) => answer(body, 'v2', 300) })
  cell(app, 0, 'featured').click()
  await sleep(50)
  assert.equal(cell(app, 0, 'status').disabled, true)
  app.dom.window.__backroomCache.setRevision('"another"')
  await waitFor(() => cell(app, 0, 'status')?.disabled === false)
  assert.equal(cell(app, 0, 'status').disabled, false, 'the row takes writes again')
  assert.equal(cell(app, 0, 'featured').getAttribute('aria-busy'), null)
})

test('a list without row versions edits no cell in place', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path) => (isList(path) ? listOf({ versions: undefined }) : incidental(method, path)))
  assert.ok(app.$$('main tbody tr').length === 3)
  assert.equal(app.$$('[data-inline-edit]').length, 0)
})

test('a list with a cell edited in place asks for versions without any instant action, and for row_actions only for its own row actions', async () => {
  const schema = tasks({ buttons: [] })
  schema.resources[0].abilities = { ...schema.resources[0].abilities, soft_delete: true }
  schema.resources[0].list_query = { trashed: { enum: ['with', 'only'] } }
  schema.resources[0].actions = [
    actionEntry({ name: 'export_rows', label: 'Export', placement: ['bulk'] }),
    actionEntry({ name: '@restore', label: 'Restore', builtin: true }),
    actionEntry({ name: '@force_delete', label: 'Delete permanently', side_effect: 'destructive', builtin: true }),
  ]
  const app = await mount('/', schema, (method, path) => (isList(path) ? listOf({ row_actions: undefined }) : incidental(method, path)))
  go(app, 'Articles')
  await sleep(300)
  const lists = app.calls.filter((call) => isList(call.path))
  assert.equal(lists.length, 1)
  assert.match(lists[0].path, /[?&]versions=1(&|$)/)
  assert.doesNotMatch(lists[0].path, /row_actions/, 'built-ins and bulk-only actions need no row_actions on a live list')
})

test('picking the value a cell already holds writes nothing', async () => {
  const app = await inlineApp((body) => ({ body: written({ ...rows()[0], ...body }, { version: 'v2' }) }))
  await pickIn(app, 0, 'status', 'Draft')
  await sleep(100)
  assert.equal(patches(app).length, 0)
  // "—" on a cell already empty writes nothing either; a value does.
  const schema = tasks()
  schema.resources[0].fields.find((each) => each['x-admin']?.name === 'status').type = ['string', 'null']
  const empty = await scriptedApp({
    schema,
    patch: (body) => answer(body, 'v2'),
    list: () => listOf({ data: rows().map((each) => ({ ...each, status: null })) }),
  })
  await pickIn(empty, 0, 'status', '—')
  await sleep(100)
  assert.equal(patches(empty).length, 0)
  await pickIn(empty, 0, 'status', 'Active')
  await sleep(100)
  assert.deepEqual(patches(empty).map((write) => write.body), [{ status: 'active' }])
})

test('an app\'s own refusal shows in the reader\'s language on the list and the record', async () => {
  const catalog = { ...ruCatalog(), app: { ...ruCatalog().app, 'Not published yet.': 'Ещё не опубликовано.', 'Already published.': 'Уже опубликовано.' } }
  const lang = (path) => (path === '/admin/lang/ru.test.json' ? { body: catalog } : null)
  const list = await mount('/resources/articles', tasks({ buttons: [] }), (method, path) => lang(path) ?? (isList(path) ? listOf() : incidental(method, path)), { bootstrap: ruBootstrap })
  await openRowMenu(list, 0)
  const unpublish = menuItems(list).find((item) => item.getAttribute('aria-description') !== null)
  assert.equal(unpublish.getAttribute('aria-description'), 'Ещё не опубликовано.')
  assert.match(unpublish.textContent, /Ещё не опубликовано\./)
  const schema = tasks()
  schema.resources[0].actions[0].primary = true
  const page = await mount('/resources/articles/records/2', schema, (method, path) =>
    lang(path) ?? (path === '/resources/articles/records/2' ? { body: record(rows()[1], { actions: { publish: 'Already published.', unpublish: null, archive: null } }) } : incidental(method, path)), { bootstrap: ruBootstrap })
  const publish = page.$$('main button').find((button) => button.getAttribute('title') !== null && button.disabled)
  assert.equal(publish.getAttribute('title'), 'Уже опубликовано.')
  assert.equal(page.dom.window.document.getElementById(publish.getAttribute('aria-describedby')).textContent, 'Уже опубликовано.')
})

test('an instant click after a cell write on its row sends the version that write answered', async () => {
  let lists = 0
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return answer(body, 'v2')
    if (method === 'POST' && path === '/resources/articles/actions/publish') return { body: completed({ message: 'Published.' }) }
    if (isList(path)) return ++lists === 1 ? listOf() : { ...listOf(), delay: 3000 }
    return incidental(method, path)
  })
  cell(app, 0, 'featured').click()
  // The write has answered once its list read starts.
  await waitFor(() => listReads(app) >= 2 && cell(app, 0, 'status').disabled === false)
  publishSlot(app).click()
  await waitFor(() => posts(app).length === 1)
  assert.deepEqual(posts(app)[0].body.expected_versions, { 1: 'v2' })
})

test('a row button\'s slot fits its label in Inter\'s medium weight, Cyrillic included', async () => {
  // What each label needs at the button's 13 px medium weight, measured from the bundled Inter,
  // plus its padding and border (1.375rem).
  const needs = { 'Перейти к содержимому': 11.534, 'Обновление…': 7.069, 'Creating…': 5.436 }
  const schema = tasks({ buttons: ['publish', 'unpublish', 'archive'] })
  const labels = Object.keys(needs)
  schema.resources[0].actions.slice(0, 3).forEach((action, index) => { action.label = labels[index] })
  const app = await mount('/resources/articles', schema, (method, path) => (isList(path) ? listOf() : incidental(method, path)))
  const widths = slots(row(app, 0)).map((slot) => parseFloat(slot.style.width))
  labels.forEach((label, index) => assert.ok(widths[index] >= needs[label], `${label}: ${widths[index]}rem < ${needs[label]}rem`))
})

// ── More row regressions ────────────────────────────────────────────────────────────────────────

/** Row 1 as a list read shows it: `title` marks which read landed, `version` its version. */
const readAs = (title, version, delay = 0) => ({ ...listOf({ data: rows().map((each) => (each.id === 1 ? { ...each, title } : each)), versions: { ...versions(), 1: version } }), delay })
const landed = (app, title) => waitFor(() => row(app, 0).textContent.includes(title))

test('a row whose version comes back to an older one sends that one, from a cell or a click', async () => {
  // A row's version is a hash of what it holds, so a row changed back reads its older version again.
  let listed = 0
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return answer(body, 'v2')
    if (method === 'POST' && path === '/resources/articles/actions/publish') return { body: completed({ message: 'Published.' }) }
    if (isList(path)) {
      const reads = ++listed
      return reads <= 1 ? listOf() : reads === 2 ? readAs('Saved', 'v2') : readAs(`Changed back ${reads}`, 'v1')
    }
    return incidental(method, path)
  })
  cell(app, 0, 'featured').click()
  await landed(app, 'Saved')
  app.dom.window.__backroomCache.afterWrite('articles')
  await landed(app, 'Changed back')
  publishSlot(app).click()
  await waitFor(() => posts(app).length === 1)
  assert.deepEqual(posts(app)[0].body.expected_versions, { 1: 'v1' })
  await waitFor(() => listReads(app) >= 4 && cell(app, 0, 'featured').disabled === false)
  cell(app, 0, 'featured').click()
  await waitFor(() => ifMatch(app).length === 2)
  assert.deepEqual(ifMatch(app), ['"v1"', '"v1"'])
})

test('a refused cell write drops the version it carried', async () => {
  // Write 1 answers v2, but the row is changed back at once: the list keeps reading v1. Write 2
  // sends v2 and is refused; write 3 sends what the list says.
  let writes = 0
  let listed = 0
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') {
      writes++
      return writes === 2 ? { status: 409, body: { error: { code: 'record_changed', message: 'Someone changed this record.' } } } : answer(body, `v${writes + 1}`)
    }
    if (isList(path)) return readAs(`Read ${++listed}`, 'v1')
    return incidental(method, path)
  })
  const settle = (reads) => waitFor(() => listReads(app) >= reads && row(app, 0).textContent.includes(`Read ${reads}`) && cell(app, 0, 'featured').disabled === false)
  cell(app, 0, 'featured').click()
  await settle(2)
  cell(app, 0, 'featured').click()
  await settle(3)
  cell(app, 0, 'featured').click()
  await waitFor(() => ifMatch(app).length === 3)
  assert.deepEqual(ifMatch(app), ['"v1"', '"v2"', '"v1"'])
})

test('a list read with new versions and offers keeps the focused switch and an open menu', async () => {
  let listed = 0
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return answer(body, 'v2')
    if (isList(path)) {
      const reads = ++listed
      return reads <= 1 ? listOf() : { ...readAs(`Read ${reads}`, `v${reads}`), body: { ...readAs(`Read ${reads}`, `v${reads}`).body, row_actions: { ...offers(), 1: { publish: 'Already published.', unpublish: null } } } }
    }
    return incidental(method, path)
  })
  const featured = cell(app, 0, 'featured')
  featured.focus()
  featured.click()
  await landed(app, 'Read 2')
  assert.ok(cell(app, 0, 'featured') === featured, 'the same switch')
  assert.ok(app.dom.window.document.activeElement === featured, 'still focused')
  // A menu open on another row stays open while the list is read again.
  cell(app, 1, 'status').click()
  await waitFor(() => menuItems(app).length === 3)
  const menu = app.$('[role=menu]')
  app.dom.window.__backroomCache.afterWrite('articles')
  await landed(app, 'Read 3')
  assert.ok(app.$('[role=menu]') === menu, 'the menu stays open')
  assert.equal(menuItems(app).length, 3)
})

test('list polish: a reply that drops a place no row uses keeps the focused switch on a measured list', async () => {
  let listed = 0
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return answer(body, 'v2')
    if (isList(path)) {
      const reads = ++listed
      // From the second read on, no row offers Publish: its place leaves, and the room changes.
      return reads <= 1 ? listOf() : { ...readAs(`Read ${reads}`, `v${reads}`), body: { ...readAs(`Read ${reads}`, `v${reads}`).body, row_actions: { ...offers(), 1: { publish: 'Already published.', unpublish: null } } } }
    }
    return incidental(method, path)
  }, { before: boxed(2400) })
  const before = parseFloat(app.$$('main colgroup col').at(-1).style.width)
  const featured = cell(app, 0, 'featured')
  featured.focus()
  featured.click()
  await landed(app, 'Read 2')
  assert.ok(parseFloat(app.$$('main colgroup col').at(-1).style.width) < before, 'the Publish place left')
  assert.ok(cell(app, 0, 'featured') === featured, 'the same switch')
  assert.ok(app.dom.window.document.activeElement === featured, 'still focused')
})

test('a one-click run and a cell write on the same row never overlap', async () => {
  const app = await mount('/resources/articles', tasks(), (method, path, body) => {
    if (method === 'PATCH' && path === '/resources/articles/records/1') return answer(body, 'v2', 300)
    if (method === 'POST' && path === '/resources/articles/actions/publish') return { body: completed({ message: 'Published.' }), delay: 300 }
    if (isList(path)) return listOf()
    return incidental(method, path)
  })
  // Clicked together, before the page shows either as busy: the run holds the row.
  publishSlot(app).click()
  cell(app, 0, 'featured').click()
  await sleep(50)
  assert.equal(posts(app).length, 1)
  assert.equal(patches(app).length, 0, 'the cell waits for the run')
  assert.equal(cell(app, 0, 'featured').disabled, true)
  assert.equal(cell(app, 1, 'featured').disabled, false, 'other rows stay usable')
  await waitFor(() => cell(app, 0, 'featured').disabled === false && publishSlot(app).disabled === false)
  // And the other way round: the cell write holds the row's run.
  cell(app, 0, 'featured').click()
  publishSlot(app).click()
  await sleep(50)
  assert.equal(patches(app).length, 1)
  assert.equal(posts(app).length, 1, 'the run waits for the cell')
  assert.equal(publishSlot(app).disabled, true)
})
