// SPA tests: one module builds every resource path; records sit under `records/`, so a key never
// reads as a collection route; an old record URL moves to today's from every way in; a panel that
// moved to another API version asks for a reload.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { incidental, mount, sleep, test, testUrl } from './harness.mjs'
import { M32_WIDGET_PROPS, article, cacheApi, fixture, m10Manifest, m32Boot, m32Define, m32Until, m9Manifest, popTo, recordReply, valueCard, widgetItem, widgetSlot, withDashboard } from './fixtures.mjs'

const RECORD = /^\/resources\/articles\/records\/([^/?]+)(\?|$)/

/** Answers each record read with that record, and the rest as the shell would. */
const records = (method, path) => {
  const key = RECORD.exec(path)?.[1]
  if (method === 'GET' && key !== undefined) return recordReply(article({ id: decodeURIComponent(key), title: `note ${decodeURIComponent(key)}` }))
  if (method === 'DELETE') return { status: 204, body: '' }
  return incidental(method, path)
}

const where = (app) => app.dom.window.location.pathname + app.dom.window.location.search + app.dom.window.location.hash
const reads = (app, key) => app.calls.filter((call) => call.method === 'GET' && call.path.split('?')[0] === `/resources/articles/records/${key}`).length
const isForm = (app) => Boolean(app.fieldInput('title'))

test('paths.ts builds every shared record vector', async () => {
  const app = await mount('/', m9Manifest(), incidental)
  const { apiPath, spaPath } = app.dom.window.__backroomPaths
  const vectors = fixture('panel-urls.json').records
  assert.ok(vectors.length >= 6)
  for (const vector of vectors) {
    assert.equal(apiPath.record(vector.slug, vector.id), vector.api, vector.id)
    assert.equal(spaPath.record(vector.slug, vector.id), vector.spa, vector.id)
    assert.equal(spaPath.edit(vector.slug, vector.id), vector.edit, vector.id)
  }
})

test('a record keyed like a route word has its own detail and edit pages', async () => {
  for (const [path, key, form] of [
    ['/resources/articles/records/count', 'count', false],
    ['/resources/articles/records/new', 'new', false],
    ['/resources/articles/records/records', 'records', false],
    ['/resources/articles/records/edit/edit', 'edit', true],
  ]) {
    const app = await mount(path, m9Manifest(), records)
    assert.equal(where(app), `/admin${path}`, `${path}: canonical, so not rewritten`)
    assert.ok(reads(app, key) >= 1, `${path}: reads record ${key}`)
    assert.equal(isForm(app), form, `${path}: ${form ? 'the edit form' : 'the detail page'}`)
  }
})

test('an old record URL is replaced by its new one, keeping the query and the hash', async () => {
  for (const [from, to, key] of [
    ['/resources/articles/7', '/resources/articles/records/7', '7'],
    ['/resources/articles/7/edit?x=1#f', '/resources/articles/records/7/edit?x=1#f', '7'],
    ['/resources/articles/records', '/resources/articles/records/records', 'records'],
    ['/resources/articles/edit', '/resources/articles/records/edit', 'edit'],
  ]) {
    const app = await mount(from, m9Manifest(), records)
    assert.equal(where(app), `/admin${to}`, from)
    assert.equal(app.dom.window.history.length, 1, `${from}: replaced, not pushed`)
    assert.ok(reads(app, key) >= 1, `${from}: the page reads record ${key}`)
  }
  for (const [path, form] of [['/resources/articles/new', true], ['/resources/articles/records/edit', false], ['/resources/articles', false]]) {
    const app = await mount(path, m9Manifest(), records)
    assert.equal(where(app), `/admin${path}`, `${path}: not rewritten`)
    assert.equal(isForm(app), form, path)
  }
  // `new` is the create form, never a record.
  const create = await mount('/resources/articles/new', m9Manifest(), records)
  assert.equal(reads(create, 'new'), 0, 'the create form reads no record')
})

test('navigate and Back/Forward move an old record path to the new one', async () => {
  const app = await mount('/', m9Manifest(), records)
  const { navigate } = app.dom.window.__backroomPaths
  navigate('/resources/articles/7?tab=main')
  await sleep(150)
  assert.equal(where(app), '/admin/resources/articles/records/7?tab=main')
  assert.ok(reads(app, '7') >= 1)
  app.dom.window.history.back()
  await sleep(150)
  assert.equal(where(app), '/admin/', 'Back returns to the page before, never to the old URL')
  app.dom.window.history.forward()
  await sleep(150)
  assert.equal(where(app), '/admin/resources/articles/records/7?tab=main')
  // An entry left from before the move (a bookmark, another tab's history) moves when it is reached.
  popTo(app, '/resources/articles/9')
  await sleep(150)
  assert.equal(where(app), '/admin/resources/articles/records/9')
  assert.ok(reads(app, '9') >= 1)
})

test('an extension\'s host.navigate with an old record path lands on the new one', async () => {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-host' })])
  const app = await mount('/', schema, (method, path) => (path.startsWith('/widgets/w') ? { body: { data: widgetItem('w', valueCard(1)) } } : records(method, path)), {
    bootstrap: m32Boot(['ext-host']),
    before: (window) => m32Define(window, 'ext-host', M32_WIDGET_PROPS),
  })
  await m32Until(() => app.$('ext-host'))
  app.$('ext-host').values.host.navigate('/resources/articles/7')
  await sleep(150)
  assert.equal(where(app), '/admin/resources/articles/records/7')
})

test('deleting a record drops its cache entry instead of reading it again', async () => {
  const app = await mount('/resources/articles/records/7', m9Manifest(), records)
  const before = reads(app, '7')
  assert.ok(before >= 1)
  await cacheApi(app).request('DELETE', '/resources/articles/records/7')
  await sleep(300)
  assert.equal(reads(app, '7'), before, 'no GET of the deleted record')
})

const MOVED = { status: 404, body: { error: { code: 'api_version', message: 'This API moved to /admin/api/v2. Update the client.', key: 'error.api_version', params: { base: '/admin/api/v2' } } } }

test('a panel on another API version shows the page-expired screen, once, with a reload', async () => {
  let schemaReads = 0
  const app = await mount('/', () => (++schemaReads, { __reply: MOVED }), incidental)
  await sleep(300)
  assert.equal(schemaReads, 1, 'no retry')
  assert.match(app.dom.window.document.body.textContent, /This page has expired/)
  const reload = app.button('Reload')
  assert.ok(reload, 'a reload button')
  reload.click()
  assert.equal(app.dom.window.__backroomReloads, 1, 'reloads once, when asked')
  // A page's own read gets the same message and isn't retried either.
  const page = await mount('/resources/articles/records/7', m9Manifest(), (method, path) => (RECORD.test(path) ? MOVED : incidental(method, path)))
  await sleep(400)
  assert.equal(reads(page, '7'), 1, 'one read')
  assert.match(page.dom.window.document.body.textContent, /This page has expired/)
})

/** The literal resource paths in TypeScript `text`, outside comments: `file:line` and the line. */
export function resourceLiterals(name, text) {
  const code = text.replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, ' '))
  const found = []
  for (const [index, line] of code.split('\n').entries()) {
    const bare = line.replace(/(^|[^:\\])\/\/.*$/, '$1')
    if (bare.includes('/resources/') || bare.includes('\\/resources\\/')) found.push(`${name}:${index + 1}: ${line.trim()}`)
  }
  return found
}

function sources(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const path = new URL(name, dir)
    if (statSync(path).isDirectory()) sources(new URL(`${name}/`, dir), out)
    else if (/\.(ts|tsx)$/.test(name)) out.push(path)
  }
  return out
}

test('only api/paths.ts writes a resource path', () => {
  const src = testUrl('../src/')
  const skipped = new Set(['api/paths.ts', 'api/wire.generated.ts'])
  const found = []
  for (const url of sources(src)) {
    const name = url.pathname.slice(src.pathname.length)
    if (!skipped.has(name)) found.push(...resourceLiterals(name, readFileSync(url, 'utf8')))
  }
  assert.deepEqual(found, [], 'build these paths with api/paths.ts')
  // The scan itself: a literal is found, a comment isn't.
  assert.equal(resourceLiterals('x.ts', 'const a = `/resources/${slug}/7`\n').length, 1)
  assert.equal(resourceLiterals('x.ts', 'const a = /^\\/resources\\/x/\n').length, 1)
  assert.equal(resourceLiterals('x.ts', '// see /resources/x\n/** `GET /resources/{slug}` */\nconst a = 1\n').length, 0)
})
