// SPA tests: old extension code against this build. The frozen modules under
// `examples/order-ops/compat/` run unmodified in the mounted SPA: two field elements written
// for an earlier release, and the showcase's own modules recorded as release-candidate fixtures.
// Each mount meets the showcase's real manifests and replies (its goldens), and the loader below
// proves which file ran: its path lies under `compat/` and its bytes have the recorded hash.
//
// The kit these modules import is the test build's copy, which `npm test` stages. To run this
// file's tests without it, build and stage first, from `ui/`:
//
//   npx vite build --mode test && node scripts/kit.mjs --test
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { existsSync, readFileSync, realpathSync } from 'node:fs'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { incidental, mount, record, shellRead, sleep, test, testUrl } from './harness.mjs'
import { completed, field, manifest, until, written } from './fixtures.mjs'

const SHOWCASE = testUrl('../../examples/order-ops/')
const COMPAT = new URL('compat/', SHOWCASE)
const COMPAT_DIR = realpathSync(fileURLToPath(COMPAT))
const FROZEN = JSON.parse(readFileSync(new URL('compat.json', COMPAT), 'utf8')).consumers
const KIT_URL = '/vendor/backroom/kit/v1/kit.js'
const KIT_FILE = testUrl('../test-dist/kit/v1/kit.js')
// Without the staged kit every frozen import fails, each test with its own unrelated-looking error.
if (!existsSync(KIT_FILE)) {
  const missing = `${fileURLToPath(KIT_FILE)} is missing: from ui/, run \`npx vite build --mode test && node scripts/kit.mjs --test\` (npm test does both)`
  // The runner reports a file that fails to load only as "test failed"; this says why.
  console.error(missing)
  throw new Error(missing)
}

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')
const golden = (name) => JSON.parse(readFileSync(new URL(`tests/golden/${name}`, SHOWCASE), 'utf8'))
const entryOf = (id) => FROZEN.find((entry) => entry.id === id)
/** The report's name for a frozen module: what it is, so a fixture is never called a release. */
const named = (id) => {
  const entry = entryOf(id)
  return entry.label === 'previous consumer' ? `frozen previous consumer ${id} (${entry.ref.slice(0, 8)})` : `frozen release-candidate fixture ${id}`
}

// ── The loader ────────────────────────────────────────────────────────────────────────────────

/** Module URLs as the bootstrap names them, and the frozen file each one runs. */
const OPS = '/vendor/backroom/ext/main/ops/'
const opsUrl = (file) => `${OPS}${file}?id=frozen`
const NOTE_URL = '/vendor/backroom/ext/main/note/note-field.js?id=frozen'
const CONSUMER_URL = '/vendor/backroom/ext/main/consumer/consumer-field.js?id=frozen'
const FILES = {
  [opsUrl('pricing.js')]: new URL('ops/pricing.js', COMPAT),
  [opsUrl('board.js')]: new URL('ops/board.js', COMPAT),
  [opsUrl('review.js')]: new URL('ops/review.js', COMPAT),
  [opsUrl('composer.js')]: new URL('ops/composer.js', COMPAT),
  [NOTE_URL]: new URL('legacy/note/note-field.js', COMPAT),
  [CONSUMER_URL]: new URL('legacy/consumer/consumer-field.js', COMPAT),
}
/** The frozen stylesheet the `ops` elements link, and its file. */
const SHEETS = { [opsUrl('ops.css')]: new URL('ops/ops.css', COMPAT) }
const OPS_TAGS = { 'pricing.js': 'ops-pricing', 'board.js': 'ops-board', 'review.js': 'ops-review', 'composer.js': 'ops-compose' }
/** The frozen `ops` extension's bootstrap entry, as the showcase's frozen mode writes it. */
const OPS_EXTENSION = {
  id: 'ops',
  elements: Object.values(OPS_TAGS),
  stylesheets: [opsUrl('ops.css')],
  lazy_only: true,
  lazy: Object.entries(OPS_TAGS).map(([file, tag]) => ({ url: opsUrl(file), elements: [tag] })),
}
const NOTE_EXTENSION = { id: 'note', elements: ['note-field'], stylesheets: [] }
const CONSUMER_EXTENSION = { id: 'consumer', elements: ['consumer-field'], stylesheets: [] }

/** The globals a module's evaluation reads, each set to the mounted window's for its import. */
const WINDOW_GLOBALS = ['customElements', 'HTMLElement', 'ShadowRoot', 'CSSStyleSheet', 'AbortController', 'Event', 'CustomEvent', 'document', 'window']

let kitMapped = false
/**
 * Maps the kit's URL to this build's kit, and loads every frozen file as a module, once per
 * process (hooks registered twice chain). A page loads each with `<script type="module">`, but
 * Node would take a file without `import` (the raw `note-field.js`) for CommonJS, which it
 * caches by path: its next window's import would never evaluate it.
 */
async function mapKit() {
  if (kitMapped) return
  kitMapped = true
  const { registerHooks } = await import('node:module')
  const frozen = pathToFileURL(`${COMPAT_DIR}/`).href
  registerHooks({
    resolve: (specifier, context, next) => (specifier === KIT_URL ? { url: KIT_FILE.href, shortCircuit: true } : next(specifier, context)),
    load: (url, context, next) => (url.startsWith(frozen) ? next(url, { ...context, format: 'module' }) : next(url, context)),
  })
}

/** One import at a time across the file: each swaps process-wide globals while it evaluates. */
let imports = Promise.resolve()
const serially = (work) => {
  const done = imports.then(work)
  imports = done.catch(() => {})
  return done
}
let windows = 0

/**
 * The `compat.json` entry of `file`, after proving it is the frozen copy: it lies under `compat/`
 * (while a frozen file equals its source, only its path tells them apart) and has the bytes
 * `compat.json` records.
 */
function frozenEntry(file) {
  const path = realpathSync(fileURLToPath(file))
  assert.ok(path.startsWith(`${COMPAT_DIR}/`), `the gate must run the frozen copy, not ${path}: it isn't under examples/order-ops/compat/`)
  const relative = path.slice(COMPAT_DIR.length + 1)
  const entry = FROZEN.find((candidate) => candidate.file === relative)
  assert.ok(entry, `${relative} has no entry in compat.json`)
  assert.equal(sha256(readFileSync(path)), entry.sha256, `frozen ${entry.id} (${entry.file}) isn't ${entry.source} at ${entry.ref}`)
  return { path, entry }
}

/** Evaluates the frozen module at `file` in `window`, once it is proven the frozen copy. */
async function importFrozen(window, file, windowId) {
  const { path, entry } = frozenEntry(file)
  await mapKit()
  return serially(async () => {
    const saved = WINDOW_GLOBALS.map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)])
    for (const name of WINDOW_GLOBALS) Object.defineProperty(globalThis, name, { value: window[name], configurable: true, writable: true })
    try {
      for (const name of WINDOW_GLOBALS) assert.ok(globalThis[name] === window[name], `${name} is the mounted window's while ${entry.id} evaluates`)
      await import(`${pathToFileURL(path).href}?w=${windowId}`)
    } finally {
      for (const [name, descriptor] of saved) {
        if (descriptor) Object.defineProperty(globalThis, name, descriptor)
        else delete globalThis[name]
      }
    }
  })
}

/**
 * Mounts the SPA with the frozen modules: `eager` URLs are imported before the bundle boots (the
 * server's page loads them with tags of its own, which the harness's document doesn't have); a
 * lazy module's `<script type="module">` is caught as the SPA inserts it, and its frozen file is
 * imported in its place, then the script's `load` (or `error`) fires. `stubs` defines a test-only
 * element in place of a URL's frozen module, and `early` defines one before boot, in an eager
 * module's place. The app records each `data-body` it shows, the
 * modules that loaded and every error a module reported.
 */
async function mountFrozen(path, schema, api, { extensions = [OPS_EXTENSION], eager = [], early = [], stubs = {}, hold = {}, settle } = {}) {
  const windowId = ++windows
  const loaded = []
  const errors = []
  const bodies = []
  const app = await mount(path, schema, api, {
    bootstrap: { identity: typeof schema.identity === 'string' && schema.identity ? schema.identity : null, extensions },
    settle,
    before: async (window) => {
      window.reportError = (error) => errors.push(error)
      window.addEventListener('error', (event) => errors.push(event.error ?? event.message))
      // Every container's `data-body`, from before the first render.
      const note = (element) => {
        const key = element.dataset.screen ? `screen:${element.dataset.screen}` : element.dataset.formElement ? `group:${element.dataset.formElement}` : null
        if (key && element.dataset.body) bodies.push([key, element.dataset.body])
      }
      new window.MutationObserver((records) => {
        for (const change of records) {
          if (change.type === 'attributes') note(change.target)
          for (const node of change.addedNodes) {
            if (node.nodeType !== 1) continue
            note(node)
            node.querySelectorAll('[data-body]').forEach(note)
          }
        }
      }).observe(window.document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-body'] })
      for (const define of early) define(window)
      for (const url of eager) {
        await importFrozen(window, FILES[url], windowId)
        loaded.push(url)
      }
      const take = (node) => {
        if (node?.nodeType !== 1 || node.tagName !== 'SCRIPT' || node.type !== 'module') return
        const url = node.getAttribute('src')
        if (!(url in FILES) && !(url in stubs)) return
        const run = async () => {
          await hold[url]
          if (url in stubs) return stubs[url](window)
          await importFrozen(window, FILES[url], windowId)
        }
        run().then(
          () => {
            loaded.push(url)
            node.dispatchEvent(new window.Event('load'))
          },
          (error) => {
            errors.push(error)
            node.dispatchEvent(new window.Event('error'))
          },
        )
      }
      // A kit element links its extension's stylesheets in its shadow root and stays hidden until
      // they load; jsdom loads no stylesheet, so the frozen one is checked and its `load` fired.
      const link = (node) => {
        if (node?.nodeType !== 1 || node.tagName !== 'LINK' || !(node.getAttribute('href') in SHEETS)) return
        const url = node.getAttribute('href')
        Promise.resolve().then(() => frozenEntry(SHEETS[url])).then(
          () => {
            loaded.push(url)
            node.dispatchEvent(new window.Event('load'))
          },
          (error) => {
            errors.push(error)
            node.dispatchEvent(new window.Event('error'))
          },
        )
      }
      const wrap = (target, catcher) => {
        for (const method of ['append', 'appendChild', 'insertBefore', 'prepend']) {
          const original = target[method]
          target[method] = function (...nodes) {
            const result = original.apply(this, nodes)
            nodes.forEach(catcher)
            return result
          }
        }
      }
      for (const parent of [window.document.head, window.document.body]) wrap(parent, take)
      wrap(window.ShadowRoot.prototype, link)
    },
  })
  return Object.assign(app, { loaded, errors, bodies })
}

/** The module URLs that loaded, without the stylesheets. */
const modulesLoaded = (app) => app.loaded.filter((url) => !(url in SHEETS))

/** The values `key`'s container showed, in order, each once per stretch. */
const bodyLog = (app, key) => app.bodies.filter(([name]) => name === key).map(([, value]) => value).filter((value, index, all) => value !== all[index - 1])
const bodyOf = (app, selector) => app.$(selector)?.dataset.body ?? 'none'

/** The happy path: `key` went pending → custom and never showed the built-in body. */
function assertStayedCustom(app, key) {
  const log = bodyLog(app, key)
  assert.ok(!log.includes('native'), `silent fallback: ${key} went ${log.join(' → ')}`)
  assert.deepEqual(log, ['pending', 'custom'], `${key} went ${log.join(' → ')}`)
}

/** No module failed to load or reported an error. */
function assertClean(app) {
  assert.deepEqual(app.errors.map((error) => String(error?.stack ?? error)), [])
}

/** Sets `input`'s value as a person typing does, so React and plain listeners both see it. */
async function typeInto(window, input, text) {
  const proto = input.tagName === 'SELECT' ? window.HTMLSelectElement.prototype : window.HTMLInputElement.prototype
  Object.getOwnPropertyDescriptor(proto, 'value').set.call(input, text)
  input.dispatchEvent(new window.Event(input.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true, composed: true }))
  await sleep(40)
}

/** The showcase's `/schema` for `role`, as its Rust test pinned it. */
const schemaOf = (role) => golden(`schema.${role}.json`)

const invalid = (fields) => ({ status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields } } })

/** A product's record reply; without `price` for a role that can't read the prices. */
const productReply = ({ prices = true } = {}) =>
  record(
    {
      id: 3, sku: 'OPS-003', name: 'Label printer', ...(prices ? { price: '229.00', sale_price: '199.00', sale_ends_on: '2099-12-31' } : {}), stock: 12,
      created_at: '2026-12-01T00:00:00Z', updated_at: '2026-12-01T00:00:00Z',
    },
    { actions: {}, version: 'p1' },
  )

/** The showcase's API for `role`: its pinned board page and OP-1006, products, options and `write`. */
function showcaseApi(role, { write, order = golden(`order-1006.${role}.json`), prices = role === 'admin' || role === 'sales' } = {}) {
  const list = golden(`orders-list.${role}.json`)
  return (method, path, body) => {
    if (shellRead(method, path)) return incidental(method, path)
    const route = path.split('?')[0]
    if (method === 'GET' && route === '/resources/orders') return { body: list }
    if (method === 'GET' && route === '/resources/orders/records/1') return { body: order }
    if (method === 'GET' && route === '/resources/products/records/3') return { body: productReply({ prices }) }
    if (method === 'GET' && route === '/resources/orders/options') {
      const field = new URLSearchParams(path.split('?')[1]).get('field')
      if (field === 'product_id') return { body: { data: [{ value: 3, label: 'Label printer' }] } }
      if (field === 'warehouse') return { body: { data: [{ value: 'ams', label: 'Amsterdam' }, { value: 'rtm', label: 'Rotterdam' }, { value: 'utr', label: 'Utrecht' }] } }
    }
    if (method === 'POST' && route === '/resources/orders/actions/confirm/dry-run') {
      const preview = golden('confirm-preview.json')
      preview.changes[0].id = body.target_ids[0]
      preview.targets.titles[0] = list.data.find((row) => String(row.id) === String(body.target_ids[0])).number
      return { body: preview }
    }
    if (method !== 'GET') return write?.(method, path, body) ?? { body: completed() }
    return incidental(method, path)
  }
}

// ── 1. Bytes ──────────────────────────────────────────────────────────────────────────────────

test('frozen modules: every compat.json entry has its recorded bytes, named by entry, source and ref', () => {
  assert.ok(FROZEN.length >= 7, 'two previous consumers and the release-candidate fixtures')
  for (const entry of FROZEN) {
    const bytes = readFileSync(new URL(entry.file, COMPAT))
    assert.equal(sha256(bytes), entry.sha256, `frozen ${entry.id} (${entry.file}) differs from ${entry.source} at ${entry.ref}`)
  }
})

// ── 2–3. The previous consumers, on a fixture resource ────────────────────────────────────────

/** A resource with a text `body` field bound to `tag`. */
function legacySchema(tag, { writable = true } = {}) {
  return manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }), field('body', { type: ['string', 'null'] }, { element: tag, writable })] })
}
const legacyApi = (write) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && path.split('?')[0] === '/resources/articles/records/1') return { body: record({ id: 1, title: 'Box', body: 'Fragile' }, { actions: {} }) }
  if (method !== 'GET') return write?.(body) ?? { body: written({ id: 1, title: 'Box', body: 'Fragile', ...body }) }
  return incidental(method, path)
}

test(`${named('note-field')}: typing sends its backroom-change to the PATCH body; a 422 on its field sets its invalid state`, async () => {
  let reject = true
  const app = await mountFrozen('/resources/articles/records/1/edit', legacySchema('note-field'), legacyApi((body) => (reject ? invalid({ body: ['Too short.'] }) : null)), { extensions: [NOTE_EXTENSION], eager: [NOTE_URL] })
  await until(() => app.$('note-field')?.shadowRoot?.querySelector('input'))
  const input = app.$('note-field').shadowRoot.querySelector('input')
  assert.equal(input.value, 'Fragile', 'the record\'s value')
  await typeInto(app.dom.window, input, 'Handle with care')
  await app.submit()
  await sleep(150)
  assert.deepEqual(app.writes().at(-1).body, { body: 'Handle with care' })
  assert.equal(input.getAttribute('aria-invalid'), 'true', 'the file reacts to invalid')
  reject = false
  await app.submit()
  await sleep(150)
  assert.deepEqual(app.writes().at(-1).body, { body: 'Handle with care' })
  assert.deepEqual(modulesLoaded(app), [NOTE_URL])
  assertClean(app)
})

test(`${named('note-field')}: read-only on the record page, its text and no input`, async () => {
  const app = await mountFrozen('/resources/articles/records/1', legacySchema('note-field'), legacyApi(), { extensions: [NOTE_EXTENSION], eager: [NOTE_URL] })
  await until(() => app.$('note-field')?.shadowRoot?.querySelector('span'), 4000)
  const shadow = app.$('note-field').shadowRoot
  assert.equal(shadow.querySelector('span').textContent, 'Fragile')
  assert.ok(shadow.querySelector('input').hidden, 'no input on the record page')
  assertClean(app)
})

test(`${named('consumer-field')}: typing sends its emitChange to the PATCH body`, async () => {
  const app = await mountFrozen('/resources/articles/records/1/edit', legacySchema('consumer-field'), legacyApi(), { extensions: [CONSUMER_EXTENSION], eager: [CONSUMER_URL] })
  await until(() => app.$('consumer-field')?.shadowRoot?.querySelector('input'))
  const input = app.$('consumer-field').shadowRoot.querySelector('input')
  assert.equal(input.value, 'Fragile')
  assert.equal(input.disabled, false)
  await typeInto(app.dom.window, input, 'Keep upright')
  await app.submit()
  await sleep(150)
  assert.deepEqual(app.writes().at(-1).body, { body: 'Keep upright' })
  assertClean(app)
})

test(`${named('consumer-field')}: its input is disabled when the field is read-only on the first render`, async () => {
  const app = await mountFrozen('/resources/articles/records/1/edit', legacySchema('consumer-field', { writable: false }), legacyApi(), { extensions: [CONSUMER_EXTENSION], eager: [CONSUMER_URL] })
  await until(() => app.$('consumer-field')?.shadowRoot?.querySelector('input'))
  assert.equal(app.$('consumer-field').shadowRoot.querySelector('input').disabled, true)
  assertClean(app)
})

// ── 4. ops-pricing ────────────────────────────────────────────────────────────────────────────

const PRODUCT_EDIT = '/resources/products/records/3/edit'
const productsApi = (role, write) => (method, path, body) => {
  if (shellRead(method, path)) return incidental(method, path)
  if (method === 'GET' && path.split('?')[0] === '/resources/products/records/3') return { body: productReply({ prices: role === 'admin' || role === 'sales' }) }
  if (method !== 'GET') return write?.(body) ?? { body: written(productReply().data) }
  return incidental(method, path)
}
const pricingShadow = (app) => app.$('ops-pricing')?.shadowRoot

test(`${named('ops-pricing')}: custom on Ada's edit; "% off" sets the sale price in the PATCH body; a 422 reaches its errors`, async () => {
  const app = await mountFrozen(PRODUCT_EDIT, schemaOf('admin'), productsApi('admin', () => invalid({ sale_price: ['Below cost.'] })))
  await until(() => bodyOf(app, '[data-form-element="pricing"]') === 'custom')
  assertStayedCustom(app, 'group:pricing')
  const shadow = pricingShadow(app)
  assert.equal(shadow.querySelector('[data-field="price"]').value, '229.00')
  await typeInto(app.dom.window, shadow.querySelector('[data-part="percent"]'), '50')
  assert.equal(shadow.querySelector('[data-field="sale_price"]').value, '114.50')
  await app.submit()
  await sleep(150)
  assert.equal(app.writes().at(-1).body.sale_price, '114.50')
  await until(() => shadow.querySelector('#sale_price-error')?.textContent)
  assert.equal(shadow.querySelector('#sale_price-error').textContent, 'Below cost.')
  assert.equal(shadow.querySelector('[data-field="sale_price"]').getAttribute('aria-invalid'), 'true')
  assert.deepEqual(modulesLoaded(app), [opsUrl('pricing.js')])
  assertClean(app)
})

test(`${named('ops-pricing')}: Ben's entries are read-only; Sam's manifest has no pricing group and loads nothing`, async () => {
  const ben = await mountFrozen(PRODUCT_EDIT, schemaOf('sales'), productsApi('sales'))
  await until(() => bodyOf(ben, '[data-form-element="pricing"]') === 'custom')
  assertStayedCustom(ben, 'group:pricing')
  const shadow = pricingShadow(ben)
  for (const name of ['price', 'sale_price', 'sale_ends_on']) assert.equal(shadow.querySelector(`[data-field="${name}"]`).disabled, true, name)
  assert.equal(shadow.querySelector('[data-part="percent"]').disabled, true)
  assertClean(ben)

  const sam = await mountFrozen('/resources/products/records/3', schemaOf('supervisor'), productsApi('supervisor'))
  await sleep(200)
  assert.ok(sam.$('[data-form-element="pricing"]') === null)
  assert.deepEqual(sam.loaded, [], 'no module and no stylesheet')
  assertClean(sam)
})

// ── 5. ops-board ──────────────────────────────────────────────────────────────────────────────

const boardShadow = (app) => app.$('ops-board')?.shadowRoot
/** The order numbers in each lane, as the board draws them. */
const lanes = (shadow) => Object.fromEntries([...shadow.querySelectorAll('[data-lane]')].map((lane) => [lane.dataset.lane, [...lane.querySelectorAll('.card .number')].map((number) => number.textContent)]))
/** Clicks the backroom dialog's run button `label`. */
async function runDialog(app, label) {
  await until(() => app.$('[role=dialog] button[type=submit]:not(:disabled)'))
  const button = [...app.$('[role=dialog]').querySelectorAll('button')].find((candidate) => candidate.textContent.trim() === label && candidate.type === 'submit')
  assert.ok(button, `the dialog's ${label} button`)
  button.click()
  await sleep(200)
}
const listReads = (app) => app.calls.filter((call) => call.method === 'GET' && call.path.split('?')[0] === '/resources/orders').length

test(`${named('ops-board')}: lanes from the showcase's board page; a move sends the version it drew`, async () => {
  const list = golden('orders-list.admin.json')
  const app = await mountFrozen('/resources/orders', schemaOf('admin'), showcaseApi('admin'))
  await until(() => bodyOf(app, '[data-screen="index"]') === 'custom')
  assertStayedCustom(app, 'screen:index')
  const shadow = boardShadow(app)
  const expected = Object.fromEntries(['pending', 'confirmed', 'dispatched', 'cancelled'].map((status) => [status, list.data.filter((row) => row.status === status).map((row) => row.number)]))
  assert.deepEqual(lanes(shadow), expected)
  const confirm = shadow.querySelector('button[data-action="confirm"]:not([disabled])')
  const id = confirm.closest('[data-id]').dataset.id
  const number = shadow.querySelector(`[data-id="${id}"] .number`).textContent
  confirm.click()
  await runDialog(app, 'Confirm')
  const dry = app.calls.find((call) => call.path === '/resources/orders/actions/confirm/dry-run')
  assert.ok(dry, 'the preview')
  assert.deepEqual(dry.body.expected_versions, { [id]: list.versions[id] })
  const run = app.writes().find((call) => call.path === '/resources/orders/actions/confirm')
  assert.ok(run, 'the run')
  assert.deepEqual(run.body.expected_versions, { [id]: list.versions[id] })
  await until(() => shadow.querySelector('.receipts'))
  assert.match(shadow.querySelector('.receipts').textContent, new RegExp(`Confirmed: ${number}`))
  assert.deepEqual(modulesLoaded(app), [opsUrl('board.js')])
  assertClean(app)
})

test(`${named('ops-board')}: a 409 stale_context draws its stale line and reads the page again`, async () => {
  const stale = { status: 409, body: { error: { code: 'stale_context', message: 'The record changed.' } } }
  const app = await mountFrozen('/resources/orders', schemaOf('admin'), showcaseApi('admin', { write: () => stale }))
  await until(() => bodyOf(app, '[data-screen="index"]') === 'custom')
  const shadow = boardShadow(app)
  const confirm = shadow.querySelector('button[data-action="confirm"]:not([disabled])')
  const number = confirm.closest('.card').querySelector('.number').textContent
  const before = listReads(app)
  confirm.click()
  await runDialog(app, 'Confirm')
  const close = [...(app.$('[role=dialog]')?.querySelectorAll('button') ?? [])].find((candidate) => /^(Close|Cancel)$/.test(candidate.textContent.trim()) || candidate.getAttribute('aria-label') === 'Close')
  close?.click()
  await until(() => shadow.querySelector('.line')?.textContent)
  assert.equal(shadow.querySelector('.line').textContent, `Not moved (stale): ${number}`)
  await until(() => listReads(app) > before)
  assert.ok(listReads(app) > before, 'the page read again')
  assertClean(app)
})

// ── 6. ops-review ─────────────────────────────────────────────────────────────────────────────

const reviewShadow = (app) => app.$('ops-review')?.shadowRoot

test(`${named('ops-review')}: the PNG's image comes from fileUrl; a PDF gets the Download link and no image`, async () => {
  const app = await mountFrozen('/resources/orders/records/1', schemaOf('admin'), showcaseApi('admin'))
  await until(() => bodyOf(app, '[data-screen="detail"]') === 'custom')
  assertStayedCustom(app, 'screen:detail')
  const shadow = reviewShadow(app)
  const image = shadow.querySelector('img')
  assert.match(image.getAttribute('src'), /\/admin\/api\/v2\/resources\/orders\/records\/1\/files\/delivery_note\?v=f1(&identity=identity)?$/)
  assert.match(shadow.querySelector('[data-part="download"]').getAttribute('href'), /\/files\/delivery_note\?v=f1&download=1(&identity=identity)?$/)
  assertClean(app)

  const order = golden('order-1006.admin.json')
  order.data.delivery_note = { ...order.data.delivery_note, name: 'delivery-note-OP-1006.pdf', type: 'application/pdf' }
  const pdf = await mountFrozen('/resources/orders/records/1', schemaOf('admin'), showcaseApi('admin', { order }))
  await until(() => bodyOf(pdf, '[data-screen="detail"]') === 'custom')
  const pdfShadow = reviewShadow(pdf)
  assert.ok(pdfShadow.querySelector('img') === null, 'no image for a PDF')
  assert.match(pdfShadow.querySelector('[data-part="download"]').textContent, /delivery-note-OP-1006\.pdf/)
  assertClean(pdf)
})

test(`${named('ops-review')}: Dina's manifest gives no image and no link`, async () => {
  const app = await mountFrozen('/resources/orders/records/1', schemaOf('dispatcher'), showcaseApi('dispatcher'))
  await until(() => bodyOf(app, '[data-screen="detail"]') === 'custom')
  assertStayedCustom(app, 'screen:detail')
  const shadow = reviewShadow(app)
  assert.ok(shadow.querySelector('img') === null)
  assert.ok(shadow.querySelector('[data-part="download"]') === null)
  assert.match(shadow.textContent, /No delivery note you can open\./)
  assertClean(app)
})

// ── 7. ops-compose (the React bundle) ─────────────────────────────────────────────────────────

const composerShadow = (app) => app.$('ops-compose')?.shadowRoot

test(`${named('ops-compose')}: custom after its first commit; product, quantity and warehouse reach the POST body; a 422 on quantity focuses its input`, async () => {
  const app = await mountFrozen('/resources/orders/new', schemaOf('sales'), showcaseApi('sales', { write: () => invalid({ quantity: ['At most 50.'] }) }))
  await until(() => bodyOf(app, '[data-screen="create"]') === 'custom', 3000)
  assertStayedCustom(app, 'screen:create')
  const shadow = composerShadow(app)
  const window = app.dom.window
  const product = shadow.querySelector('[data-field="product_id"]')
  await typeInto(window, product, 'Label')
  await until(() => shadow.querySelector('li[role="option"]'))
  shadow.querySelector('li[role="option"]').dispatchEvent(new window.MouseEvent('mousedown', { bubbles: true, cancelable: true, composed: true }))
  await sleep(50)
  await typeInto(window, shadow.querySelector('[data-field="quantity"]'), '2')
  await until(() => shadow.querySelector('[data-field="warehouse"] option[value="ams"]'))
  await typeInto(window, shadow.querySelector('[data-field="warehouse"]'), 'ams')
  await until(() => shadow.querySelector('[data-part="estimate"]'))
  assert.match(shadow.querySelector('[data-part="estimate"]').textContent, /458\.00/)
  await app.type(app.fieldInput('Customer'), 'Delta Hardware')
  await app.submit()
  await sleep(200)
  const post = app.writes().at(-1)
  assert.equal(post.method, 'POST')
  assert.equal(post.body.product_id, 3)
  assert.equal(post.body.quantity, 2)
  assert.equal(post.body.warehouse, 'ams')
  const quantity = shadow.querySelector('[data-field="quantity"]')
  await until(() => shadow.activeElement === quantity)
  assert.ok(shadow.activeElement === quantity, 'the 422 focused the composer\'s quantity')
  assert.match(shadow.querySelector('#quantity-error').textContent, /At most 50\./)
  assert.deepEqual(modulesLoaded(app), [opsUrl('composer.js')])
  assertClean(app)
})

test(`${named('ops-compose')}: Sam's edit has read-only product and quantity, a writable warehouse and no estimate`, async () => {
  const app = await mountFrozen('/resources/orders/records/1/edit', schemaOf('supervisor'), showcaseApi('supervisor'))
  await until(() => bodyOf(app, '[data-screen="edit"]') === 'custom', 3000)
  assertStayedCustom(app, 'screen:edit')
  const shadow = composerShadow(app)
  assert.equal(shadow.querySelector('[data-field="product_id"]').disabled, true)
  assert.equal(shadow.querySelector('[data-field="quantity"]').disabled, true)
  assert.equal(shadow.querySelector('[data-field="warehouse"]').disabled, false)
  await sleep(200)
  assert.ok(shadow.querySelector('[data-part="estimate"]') === null, 'no estimate without a price')
  assertClean(app)
})

// ── 8. Recovery: each binding, its module replaced by one that throws on its first render ──────

/**
 * Defines `tag` as an element whose every `property` set throws, in place of a frozen module. Its
 * `throws` counts them, so a test can tell the fallback it sees came from this element.
 */
const thrower = (tag, property) => {
  const define = (window) => {
    class Broken extends window.HTMLElement {}
    Object.defineProperty(Broken.prototype, property, {
      set() {
        define.throws++
        throw new Error(`${tag} failed on its first render`)
      },
      configurable: true,
    })
    window.customElements.define(tag, Broken)
  }
  define.throws = 0
  return define
}

test('frozen recovery: a throwing field element falls back to the built-in input, which still writes', async () => {
  // The eager module's place: the test-only element is defined before boot, as the frozen file
  // would be, so the SPA upgrades it, it throws, and the input below is the fallback.
  const broken = thrower('note-field', 'value')
  const app = await mountFrozen('/resources/articles/records/1/edit', legacySchema('note-field'), legacyApi(), { extensions: [NOTE_EXTENSION], early: [broken] })
  await until(() => broken.throws > 0)
  assert.ok(broken.throws > 0, 'the element threw before the fallback')
  await until(() => app.fieldInput('body'))
  const input = app.fieldInput('body')
  assert.ok(input, 'the built-in input')
  assert.equal(input.value, 'Fragile')
  await app.type(input, 'Typed natively')
  await app.submit()
  await sleep(150)
  assert.deepEqual(app.writes().at(-1).body, { body: 'Typed natively' })
})

test('frozen recovery: a throwing pricing group falls back to its standard fields', async () => {
  const broken = thrower('ops-pricing', 'form')
  const app = await mountFrozen(PRODUCT_EDIT, schemaOf('admin'), productsApi('admin'), { stubs: { [opsUrl('pricing.js')]: broken } })
  await until(() => bodyOf(app, '[data-form-element="pricing"]') === 'native')
  assert.ok(broken.throws > 0, 'the element threw')
  assert.equal(app.fieldInput('Price')?.value, '229.00', 'the standard price input')
})

test('frozen recovery: a throwing board gives way to the table with the same rows and no second read; the happy-path check sees it', async () => {
  const broken = thrower('ops-board', 'page')
  const app = await mountFrozen('/resources/orders', schemaOf('admin'), showcaseApi('admin'), { stubs: { [opsUrl('board.js')]: broken } })
  await until(() => bodyOf(app, '[data-screen="index"]') === 'native')
  assert.ok(broken.throws > 0, 'the element threw')
  assert.equal(app.$$('table tbody tr').length, 15)
  assert.equal(listReads(app), 1)
  // The control: the happy path's check fails on a module that fell back.
  assert.throws(() => assertStayedCustom(app, 'screen:index'), /silent fallback/)
})

test('frozen recovery: a throwing review gives way to the standard details', async () => {
  const broken = thrower('ops-review', 'detail')
  const app = await mountFrozen('/resources/orders/records/1', schemaOf('admin'), showcaseApi('admin'), { stubs: { [opsUrl('review.js')]: broken } })
  await until(() => bodyOf(app, '[data-screen="detail"]') === 'native')
  assert.ok(broken.throws > 0, 'the element threw')
  assert.match(app.$('[data-screen="detail"]').textContent, /OP-1006/)
})

test('frozen recovery: a composer that throws after a draft was typed falls back with the draft kept', async () => {
  let release
  const held = new Promise((resolve) => { release = resolve })
  const broken = thrower('ops-compose', 'form')
  const app = await mountFrozen('/resources/orders/new', schemaOf('sales'), showcaseApi('sales'), {
    stubs: { [opsUrl('composer.js')]: broken },
    hold: { [opsUrl('composer.js')]: held },
  })
  await until(() => app.fieldInput('Customer'))
  await app.type(app.fieldInput('Customer'), 'Draft Co')
  release()
  await until(() => bodyOf(app, '[data-screen="create"]') === 'native', 3000)
  assert.ok(broken.throws > 0, 'the element threw')
  assert.equal(app.fieldInput('Customer').value, 'Draft Co', 'the draft is kept')
  assert.ok(app.fieldInput('Quantity'), 'the built-in quantity')
})
