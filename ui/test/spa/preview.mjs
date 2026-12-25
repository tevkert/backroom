// "Preview changes" on the create and edit pages: the dry run of exactly what Save sends.
import assert from 'node:assert/strict'
import { incidental, mount, record, sleep, test } from './harness.mjs'
import { field, m17FileHints, m9Manifest, manifest, press, recordReply, resourceEntry, written } from './fixtures.mjs'

const dry = (extra = {}) => ({ status: 'dry_run', op: 'update', changes: [], changes_hidden: 0, confirmation: false, ...extra })
const READ_ONLY = { status: 403, body: { error: { code: 'forbidden', key: 'impersonation.read_only', params: {}, message: 'Read-only.' } } }
const dialog = (app) => app.$$('[role=dialog]').at(-1) ?? null
const inDialog = (app, text) => [...(dialog(app)?.querySelectorAll('button') ?? [])].find((button) => button.textContent.trim() === text)
const previewButton = (app) => app.$('form button[data-submit=preview]')
const isDryRun = (call) => call.path.endsWith('/dry-run')
const dryRuns = (app) => app.calls.filter(isDryRun)

/** The edit page of article 1, whose dry run answers `preview` (a reply or a function of the body). */
function editPage(preview, { schema = m9Manifest(), api } = {}) {
  return mount('/resources/articles/records/1/edit', schema, (method, path, body) => {
    const own = api?.(method, path, body)
    if (own) return own
    if (method === 'PATCH' && path === '/resources/articles/records/1/dry-run') return typeof preview === 'function' ? preview(body) : preview
    if (method === 'PATCH' && path === '/resources/articles/records/1') return { body: written({ id: 1, title: 'Changed' }) }
    return path.startsWith('/resources/articles/records/1') ? recordReply() : incidental(method, path)
  })
}

test('the edit preview sends what Save sends, with If-Match, and lists before → after with their tags', async () => {
  const answer = dry({
    changes: [
      { field: 'title', before: 'Hello', after: 'Changed' },
      { field: 'status', before: 'published', after: 'draft', origin: 'derived' },
      { field: 'updated_at', before: '2026-01-01T00:00:00Z', after: '2026-01-02T00:00:00Z', origin: 'server' },
    ],
  })
  let saved = 0
  const app = await editPage({ body: answer }, {
    api: (method, path) => (method === 'PATCH' && path === '/resources/articles/records/1' && saved++ === 0 ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { body: ['Bad.'] } } } } : undefined),
  })
  await app.type(app.fieldInput('title'), 'Changed')
  await app.click(previewButton(app))
  assert.deepEqual(dryRuns(app).map((call) => `${call.method} ${call.path}`), ['PATCH /resources/articles/records/1/dry-run'])
  assert.equal(app.preconditions.at(-1), '"v1"', 'the preview carries the form\'s version')
  const shown = dialog(app)
  assert.match(shown.textContent, /Preview changes/)
  assert.match(shown.textContent, /Validation and the final checks run when you save, so saving can still be refused\./)
  assert.doesNotMatch(shown.textContent, /new lines/, 'an edit has only the validation sentence')
  const status = shown.querySelector('[data-change=status]')
  assert.ok(status.querySelector('[data-tone], .rounded-full, span'), 'the enum shows as its badge')
  assert.match(status.textContent, /Published.*→.*Draft/)
  assert.match(status.textContent, /Set when saved/)
  assert.match(shown.querySelector('[data-change=updated_at]').textContent, /Set by the server/)
  assert.doesNotMatch(shown.querySelector('[data-change=title]').textContent, /Set (when saved|by the server)/, 'what the body sent has no tag')
  assert.match(shown.querySelector('[data-change=title] .sr-only').textContent, /title: from Hello to Changed/i)
  // The form's own Save sends the same body (refused here, so the page stays).
  await app.click(inDialog(app, 'Back to editing'))
  await app.submit()
  await sleep(100)
  const saves = () => app.writes().filter((call) => !isDryRun(call))
  assert.deepEqual(saves()[0].body, dryRuns(app)[0].body, 'the bodies compare equal')
  // Save from the dialog: the previewed body, once, then the record page.
  await app.click(previewButton(app))
  await app.click(inDialog(app, 'Save changes'))
  await sleep(100)
  assert.equal(saves().length, 2)
  assert.deepEqual(saves()[1].body, dryRuns(app)[1].body)
  assert.ok(dialog(app) === null)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
})

test('the create preview posts the create body and shows only the new values', async () => {
  const app = await mount('/resources/articles/new', m9Manifest(), (method, path) =>
    method === 'POST' && path === '/resources/articles/dry-run'
      ? { body: dry({ op: 'create', changes: [{ field: 'title', after: 'Fresh' }, { field: 'status', after: 'draft', origin: 'server' }] }) }
      : method === 'POST' && path === '/resources/articles' ? { status: 201, body: written({ id: 2, title: 'Fresh' }) } : incidental(method, path))
  await app.type(app.fieldInput('title'), 'Fresh')
  await app.click(previewButton(app))
  const [call] = dryRuns(app)
  assert.equal(`${call.method} ${call.path}`, 'POST /resources/articles/dry-run')
  assert.doesNotMatch(dialog(app).querySelector('[data-change=title]').textContent, /→/, 'after only')
  assert.match(dialog(app).querySelector('[data-change=title]').textContent, /Fresh/)
  await app.click(inDialog(app, 'Back to editing'))
  assert.ok(dialog(app) === null)
  await app.submit()
  const save = app.writes().find((one) => one.path === '/resources/articles')
  assert.deepEqual(save.body, call.body, 'Save sends what was previewed')
})

/** An invoice with inline `lines` (SKU, Quantity), whose line resource titles rows by SKU. */
function invoiceSchema() {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('title', { type: 'string' }),
      field('lines', {
        title: 'Lines',
        type: 'object',
        additionalProperties: false,
        required: ['rows'],
        properties: {
          version: { type: 'string' },
          rows: { type: 'array', maxItems: 50, items: { type: 'object', additionalProperties: false, properties: { id: { type: 'integer' }, sku: field('sku', { title: 'SKU', type: 'string' }), quantity: field('quantity', { title: 'Quantity', type: 'integer', default: 1 }) } } },
        },
      }, { kind: 'inline_related', inline: { resource: 'lines', key: 'id', foreign_key: 'invoice_id', max_items: 50, can_create: true, can_update: true, can_delete: true, reorderable: false } }),
    ],
  })
  schema.resources.push(resourceEntry({ slug: 'lines', label: 'Line', plural_label: 'Lines', id_field: 'id', title_field: 'sku', capabilities: { create: true, update: true, delete: true }, fields: [field('id', { type: 'integer' }, { writable: false }), field('sku', { type: 'string' })], actions: [] }))
  return schema
}
const LINES = { rows: [{ id: 11, sku: 'A', quantity: 1 }, { id: 12, sku: 'B', quantity: 2 }], version: 'set1', labels: {} }

test('inline lines show as new, changed and removed lines, titled from the form\'s rows, with a row\'s hidden count', async () => {
  const lines = {
    field: 'lines', create: 1, update: 1, delete: 1,
    rows: [
      { change: 'update', index: 0, id: '12', changes: [{ field: 'quantity', before: 2, after: 5 }], changes_hidden: 1 },
      { change: 'create', index: 1, changes: [{ field: 'sku', after: 'D' }], changes_hidden: 0 },
      { change: 'delete', id: '11' },
    ],
  }
  const app = await mount('/resources/articles/records/1/edit', invoiceSchema(), (method, path) => {
    if (path === '/resources/articles/records/1/dry-run') return { body: dry({ changes: [lines] }) }
    return path.startsWith('/resources/articles/records/1') ? { body: record({ id: 1, title: 'Invoice' }, { inline: { lines: LINES } }) } : incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Renamed')
  await app.click(previewButton(app))
  const section = dialog(app).querySelector('[data-inline-change=lines]')
  assert.ok(section, 'the inline field has its own heading')
  const items = [...section.querySelectorAll('[data-row-change]')].map((item) => item.textContent)
  assert.match(items[0], /^~ B/)
  assert.match(items[0], /2.*→.*5/)
  assert.match(items[0], /and 1 more you can’t see/)
  assert.match(items[1], /^\+ New line.*D/)
  assert.match(items[2], /^− A$/, 'a removed line is titled from the form\'s copy')
})

test('a create with lines adds the lines sentence; an unknown server value shows only its tag', async () => {
  const lines = { field: 'lines', create: 1, update: 0, delete: 0, rows: [{ change: 'create', index: 0, changes: [{ field: 'sku', after: 'N' }, { field: 'invoice_id', after: null, origin: 'server' }], changes_hidden: 0 }] }
  const app = await mount('/resources/articles/new', invoiceSchema(), (method, path) =>
    path === '/resources/articles/dry-run' ? { body: dry({ op: 'create', changes: [{ field: 'title', after: 'New' }, lines] }) } : incidental(method, path))
  await app.type(app.fieldInput('title'), 'New')
  await app.click([...app.$$('[data-field=lines] button')].find((button) => button.textContent.trim() === 'Add row'))
  await app.type(app.$('[data-field=lines] fieldset [data-path=sku] input'), 'N')
  await app.click(previewButton(app))
  assert.match(dialog(app).textContent, /saving can still be refused\. The new lines’ own rules also run then\./)
  const key = dialog(app).querySelector('[data-row-change] [data-change=invoice_id] dd')
  assert.equal(key.textContent, 'Set by the server', 'only the tag')
})

test('an image shows each side\'s file name, read out too; an inline field with no row changes shows nothing', async () => {
  const schema = invoiceSchema()
  schema.resources[0].fields.push(field('photo', { type: ['object', 'null'], title: 'Photo' }, m17FileHints))
  const image = (name, size) => ({ name, type: 'image/png', size })
  const answers = [
    dry({ changes: [{ field: 'photo', before: image('old.png', 3), after: image('new.png', 4) }] }),
    dry({ changes: [{ field: 'lines', create: 0, update: 0, delete: 0, rows: [] }] }),
  ]
  const app = await mount('/resources/articles/records/1/edit', schema, (method, path) => {
    if (path === '/resources/articles/records/1/dry-run') return { body: answers.shift() }
    return path.startsWith('/resources/articles/records/1') ? { body: record({ id: 1, title: 'Invoice' }, { inline: { lines: LINES } }) } : incidental(method, path)
  })
  await app.type(app.fieldInput('title'), 'Renamed')
  await app.click(previewButton(app))
  const photo = dialog(app).querySelector('[data-change=photo] dd')
  const [shown, read] = photo.children
  assert.equal(shown.textContent, 'old.png → new.png')
  assert.equal(read.textContent, 'Photo: from old.png to new.png')
  await app.click(inDialog(app, 'Back to editing'))
  await app.click(previewButton(app))
  assert.ok(dialog(app).querySelector('[data-inline-change]') === null, 'no empty heading')
  assert.match(dialog(app).textContent, /Nothing would change\./)
})

test('the hidden count and "nothing would change" each show their own line', async () => {
  let answer = dry({ changes_hidden: 2 })
  const app = await editPage(() => ({ body: answer }))
  await app.click(previewButton(app))
  assert.match(dialog(app).textContent, /2 fields you can’t see are written too\./)
  assert.doesNotMatch(dialog(app).textContent, /Nothing would change/)
  await app.click(inDialog(app, 'Back to editing'))
  answer = dry()
  await app.click(previewButton(app))
  assert.match(dialog(app).textContent, /Nothing would change\./)
})

test('a refusal shows its message and disables Save with that reason', async () => {
  const app = await editPage({ body: dry({ refused: 'confirmation_unsupported', refusal_message: 'Agents may not edit articles.' }) })
  await app.type(app.fieldInput('title'), 'x')
  await app.click(previewButton(app))
  assert.match(dialog(app).querySelector('[role=alert]').textContent, /Agents may not edit articles\./)
  const save = inDialog(app, 'Save changes')
  assert.ok(save.disabled)
  assert.equal(save.title, 'Agents may not edit articles.')
})

test('a 409 from the dialog\'s Save, or from the preview, opens the conflict dialog; Overwrite saves under the latest version', async () => {
  const conflict = { status: 409, body: { error: { code: 'record_changed', message: 'Changed.' } } }
  for (const from of ['save', 'preview']) {
    // Once a 409 went out, the record reads as someone else saved it.
    let changed = false
    const refuse = () => {
      changed = true
      return conflict
    }
    const app = await editPage(() => (from === 'preview' && !changed ? refuse() : { body: dry({ changes: [{ field: 'title', before: 'Hello', after: 'Mine' }] }) }), {
      api: (method, path) => {
        if (method === 'PATCH' && path === '/resources/articles/records/1') return from === 'save' && !changed ? refuse() : { body: written({ id: 1, title: 'Mine' }, { version: 'v3' }) }
        if (method === 'GET' && path === '/resources/articles/records/1' && changed) return recordReply({ id: 1, title: 'Theirs', body: 'Text', status: 'published', meta: null, updated_at: new Date().toISOString() }, 'v2')
        return undefined
      },
    })
    await app.type(app.fieldInput('title'), 'Mine')
    await app.click(previewButton(app))
    if (from === 'save') await app.click(inDialog(app, 'Save changes'))
    await sleep(150)
    assert.match(dialog(app).textContent, /Theirs/, `${from}: the conflict dialog shows the latest record`)
    await app.click(inDialog(app, 'Overwrite with mine'))
    await sleep(100)
    const saves = app.writes().filter((call) => !isDryRun(call))
    assert.deepEqual(saves.at(-1).body, { title: 'Mine' })
    assert.equal(app.preconditions.at(-1), '"v2"', `${from}: under the latest version`)
  }
})

test('a 422 from the preview shows on the form; a 422 or 403 re-checks nothing and toasts nothing', async () => {
  let reply = { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields: { title: ['Too long.'] } } } }
  const app = await editPage(() => reply)
  let toasts = 0
  app.dom.window.addEventListener('backroom:read-only-refused', () => toasts++)
  const reads = () => app.calls.filter((call) => call.method === 'GET').length
  await app.type(app.fieldInput('title'), 'Far too long')
  const before = reads()
  await app.click(previewButton(app))
  await sleep(150)
  assert.ok(dialog(app) === null, 'the dialog closes')
  assert.match(app.$('main').textContent, /Too long\./)
  assert.match(app.$('main').textContent, /Fix this field/)
  assert.equal(reads(), before, 'no revalidation, no list refetch')
  reply = READ_ONLY
  await app.click(previewButton(app))
  await sleep(150)
  assert.equal(toasts, 0, 'no read-only toast')
  assert.equal(reads(), before, 'no revalidation')
  assert.doesNotMatch(app.dom.window.document.body.textContent, /Changes are off/)
})

test('typing sends nothing; an edit, a close, Escape or a Save in flight drops the preview\'s reply', async () => {
  const slow = { body: dry({ changes: [{ field: 'title', before: 'Hello', after: 'Late' }] }), delay: 400 }
  const app = await editPage(() => slow, { api: (method, path) => (method === 'PATCH' && path === '/resources/articles/records/1' ? { body: written({ id: 1, title: 'Saved' }), delay: 50 } : undefined) })
  await app.type(app.fieldInput('title'), 'One')
  await app.type(app.fieldInput('title'), 'Two')
  assert.equal(app.writes().length, 0, 'no request while typing')
  // An edit while the preview is in flight.
  await app.click(previewButton(app))
  await app.type(app.fieldInput('title'), 'Three')
  await sleep(500)
  assert.ok(dialog(app) === null, 'an edit drops the reply and closes the dialog')
  // Back to editing, and Escape.
  for (const close of [() => app.click(inDialog(app, 'Back to editing')), () => press(app, 'Escape')]) {
    await app.click(previewButton(app))
    await close()
    await sleep(500)
    assert.ok(dialog(app) === null)
  }
  // Save after a preview: the late preview reply shows nothing, and the save completes.
  await app.click(previewButton(app))
  await app.submit()
  await sleep(500)
  assert.ok(!app.$('[data-preview]'), 'no dialog content')
  assert.equal(app.writes().filter((call) => !isDryRun(call)).length, 1)
  assert.equal(app.dom.window.location.pathname, '/admin/resources/articles/records/1')
})

test('an edit after the answer landed closes the dialog and its Save', async () => {
  const app = await editPage({ body: dry({ changes: [{ field: 'title', before: 'Hello', after: 'One' }] }) })
  await app.type(app.fieldInput('title'), 'One')
  await app.click(previewButton(app))
  await sleep(50)
  assert.ok(inDialog(app, 'Save changes') !== undefined && app.$('[data-preview]') !== null, 'the answer is shown')
  // A field element's late change, while the dialog is open.
  await app.type(app.fieldInput('title'), 'Two')
  await sleep(50)
  assert.ok(dialog(app) === null, 'the stale answer and its Save are gone')
  assert.equal(app.writes().filter((call) => !isDryRun(call)).length, 0)
})

test('no button without preview_changes; disabled while saving', async () => {
  const off = m9Manifest()
  off.resources[0].preview_changes = false
  const quiet = await editPage({ body: dry() }, { schema: off })
  assert.ok(previewButton(quiet) === null)
  const app = await editPage({ body: dry() }, { api: (method, path) => (method === 'PATCH' && path === '/resources/articles/records/1' ? { body: written({ id: 1, title: 'x' }), delay: 400 } : undefined) })
  assert.ok(previewButton(app) && !previewButton(app).disabled)
  await app.type(app.fieldInput('title'), 'x')
  await app.submit()
  assert.ok(previewButton(app)?.disabled, 'disabled while the save is in flight')
})
