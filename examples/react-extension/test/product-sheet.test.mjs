// The built sheet (`package.json`'s `backroom.out`) in a jsdom window, through the kit's harness:
// readiness, declining, the four states, move outcomes, the theme, cleanup and the payload.
// DOM nodes are compared with `===`, never with `assert.equal` (which would print the window).
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { after, before, test } from 'node:test'
import { gzipSync } from 'node:zlib'
import { JSDOM } from 'jsdom'
import { fakeHost, fakeRecord, mountScreen, scenario, settle, setupDom } from '../_kit/testing.js'

const pkg = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8'))
const bundle = new URL(`../${pkg.backroom.out}/product-sheet.js`, import.meta.url)
const TAG = 'catalog-product-sheet'
/** The largest gzip -9 payload the sheet may grow to (React and ReactDOM are most of it). */
const GUARD = 72 * 1024

let dom
before(async () => {
  dom = setupDom(JSDOM)
  await import(bundle.href)
})
after(() => dom.cleanup())

/** Waits until `check()` is true (React commits on its own schedule), failing after `ms`. */
async function until(check, what, ms = 2000) {
  const end = Date.now() + ms
  while (!check()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`)
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
}

const product = (values = {}, options = {}) =>
  fakeRecord(
    { name: 'Linen tote', price: '24.00', stock: 12, cost_cents: 950, image: { name: 'tote.jpg' }, ...values },
    { id: 7, files: { image: '/files/tote.jpg' }, actions: [{ action: 'restock', label: 'Restock' }], ...options },
  )
const mount = (detail) => mountScreen(TAG, { mode: 'detail', detail })
const shadow = (mounted) => mounted.el.shadowRoot
/** The container the glue renders into (the kit's own `<style>` may come first). */
const containerOf = (mounted) => [...shadow(mounted).children].find((node) => node.tagName === 'DIV')
const text = (mounted) => shadow(mounted).textContent

test('1. ready after the first commit, with the sheet drawn; never for a first render that throws', async () => {
  const mounted = await mount(product())
  let seen = 0
  await until(() => {
    // Whenever it has become ready, the drawn sheet is already there.
    if (mounted.readied) {
      assert.ok(shadow(mounted).querySelector('h2') !== null, 'drawn when ready')
      seen++
    }
    return mounted.readied
  }, 'ready')
  assert.equal(seen, 1)
  assert.equal(shadow(mounted).querySelector('h2').textContent, 'Linen tote')
  assert.equal(mounted.declined, undefined)
  mounted.unmount()

  const broken = await mount(product({ name: { not: 'text' } }))
  await until(() => broken.declined !== undefined, 'decline')
  assert.equal(broken.readied, false, 'a first render that throws never readies')
  broken.unmount()
})

test('2. a render error declines with its text, on the first render or a later one; the bundle has no test hook', async () => {
  const first = await mount(product({ name: { not: 'text' } }))
  await until(() => first.declined !== undefined, 'decline')
  assert.match(first.declined, /Objects are not valid as a React child|Minified React error #31/)
  assert.equal(first.readied, false)
  first.unmount()

  const later = await mount(product())
  await until(() => later.readied, 'ready')
  await later.update(product({ name: { not: 'text' } }))
  await until(() => later.declined !== undefined, 'decline after ready')
  assert.equal(later.readied, true)
  later.unmount()
  assert.doesNotMatch(readFileSync(bundle, 'utf8'), /__test|__backroom/)
})

test('3. the states: restricted, pending, missing, stale, and a revoked record', async () => {
  const shown = await mount(product())
  await until(() => shown.readied, 'ready')
  assert.ok(shadow(shown).querySelector('[data-field="cost_cents"]') !== null)
  assert.equal(shadow(shown).querySelector('[data-field="cost_cents"]').textContent, '€9.50')
  assert.equal(shadow(shown).querySelector('img').getAttribute('src'), '/files/tote.jpg')
  shown.unmount()

  const restricted = await mount(scenario(product(), 'restricted', ['cost_cents']))
  await until(() => restricted.readied, 'ready')
  assert.ok(shadow(restricted).querySelector('[data-field="cost_cents"]') === null, 'no unit cost')
  restricted.unmount()

  const pending = await mount(scenario(product(), 'pending'))
  await until(() => pending.readied, 'ready')
  assert.equal(shadow(pending).querySelector('[role="status"]').textContent, 'Loading the product…')
  assert.ok(shadow(pending).querySelector('h2') === null)
  pending.unmount()

  const missing = await mount(scenario(product(), 'missing', ['image']))
  await until(() => missing.readied, 'ready')
  assert.ok(shadow(missing).querySelector('img') === null, 'no image')
  assert.equal(shadow(missing).querySelector('h2').textContent, 'Linen tote')
  missing.unmount()

  const record = product()
  const stale = await mount(scenario(record, 'stale'))
  await until(() => stale.readied, 'ready')
  shadow(stale).querySelector('button').click()
  await until(() => record.runs.length === 1, 'the move')
  await until(() => shadow(stale).querySelector('[role="status"]').textContent !== '', 'its outcome')
  assert.equal(shadow(stale).querySelector('[role="status"]').textContent, 'Not run (stale).')
  assert.deepEqual(record.runs.map((run) => run.result), [{ kind: 'refused', code: 'stale' }])
  assert.equal(stale.refreshes, 0)
  stale.unmount()

  // A record this viewer may no longer see: the page hands the screen no record and an error.
  const revoked = await mount(fakeRecord(null, { state: 'error', error: { code: 'not_found', message: 'This product is gone.' } }))
  await until(() => revoked.readied, 'ready')
  assert.equal(shadow(revoked).querySelector('[role="alert"]').textContent, 'This product is gone.')
  assert.ok(shadow(revoked).querySelector('h2') === null && shadow(revoked).querySelector('button') === null, 'no record drawn')
  revoked.unmount()
})

test('4. each move outcome draws its line, and the sheet never refreshes', async () => {
  const outcomes = [
    [{ kind: 'done', outcome: { status: 'completed' } }, 'Done.'],
    [{ kind: 'done', outcome: { status: 'pending_approval' } }, 'Waiting for approval.'],
    [{ kind: 'done', outcome: { status: 'queued', run_id: 'r1' } }, 'Queued.'],
    [{ kind: 'refused', code: 'busy' }, 'Not run (busy).'],
    [{ kind: 'failed', code: 'failed', message: 'The supplier is offline.' }, 'The supplier is offline.'],
    [{ kind: 'cancelled' }, ''],
  ]
  for (const [result, line] of outcomes) {
    const mounted = await mount(product({}, { actions: [{ action: 'restock', label: 'Restock', result }] }))
    await until(() => mounted.readied, 'ready')
    shadow(mounted).querySelector('button').click()
    await settle()
    await new Promise((resolve) => setTimeout(resolve, 20))
    assert.equal(shadow(mounted).querySelector('[role="status"]').textContent, line, JSON.stringify(result))
    assert.equal(mounted.refreshes, 0, 'no refresh after a move')
    mounted.unmount()
  }
})

test('5. a new theme restyles the same root, without a remount', async () => {
  const mounted = await mount(product())
  await until(() => mounted.readied, 'ready')
  const sheet = shadow(mounted).querySelector('.sheet')
  assert.equal(sheet.dataset.theme, 'light')
  mounted.el.context = { ...mounted.el.context, theme: 'dark' }
  await until(() => sheet.dataset.theme === 'dark', 'the dark theme')
  assert.ok(shadow(mounted).querySelector('.sheet') === sheet, 'the same node')
  mounted.unmount()
})

test('6. removal unmounts after a microtask; a move keeps the root and its state; mounts are independent', async () => {
  const first = product()
  const mounted = await mount(first)
  await until(() => mounted.readied, 'ready')
  const container = containerOf(mounted)
  assert.ok(container !== undefined && container.querySelector('.sheet') !== null)
  // Every later call to backroom's `ready`, counted: the first commit was the only one.
  let readyCalls = 0
  const hostReady = mounted.el.ready
  mounted.el.ready = () => {
    readyCalls++
    hostReady()
  }
  // Its state: the last outcome, drawn after a click.
  shadow(mounted).querySelector('button').click()
  await until(() => shadow(mounted).querySelector('[role="status"]').textContent === 'Done.', 'the outcome')
  const elsewhere = document.createElement('section')
  document.body.append(elsewhere)
  elsewhere.append(mounted.el) // disconnected and connected again in one task
  await settle()
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.ok(containerOf(mounted) === container, 'the same container')
  assert.equal(shadow(mounted).querySelector('[role="status"]').textContent, 'Done.', 'the same state')
  assert.equal(readyCalls, 0, 'a move or a new outcome calls no second ready()')

  // Two at once, each with its own root and state.
  const other = await mount(product())
  await until(() => other.readied, 'a second mount')
  assert.equal(shadow(other).querySelector('[role="status"]').textContent, '', 'its own state')

  const button = shadow(mounted).querySelector('button')
  mounted.unmount()
  assert.ok(container.parentNode !== null, 'not unmounted inside the disconnection')
  await settle()
  assert.ok(container.parentNode === null, 'the container is gone')
  button.click()
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.equal(first.runs.length, 1, 'a kept node runs no handler')
  assert.equal(shadow(other).querySelector('h2').textContent, 'Linen tote', 'the other mount still draws')

  // Mount, unmount, mount again: a new root that works.
  other.unmount()
  const again = await mount(product())
  await until(() => again.readied, 'mounted again')
  assert.equal(shadow(again).querySelector('h2').textContent, 'Linen tote')
  again.unmount()
  elsewhere.remove()
})

test('8. its own React, and only the kit\'s styles, under the page\'s nonce', async () => {
  const NONCE = 'r4nd0m-n0nce'
  const mounted = await mountScreen(TAG, { mode: 'detail', detail: product(), host: fakeHost({ nonce: NONCE }) })
  await until(() => mounted.readied, 'ready')
  assert.equal(window.React, undefined)
  const root = shadow(mounted)
  const sheets = root.adoptedStyleSheets?.length ?? 0
  const styles = root.querySelectorAll('style').length
  assert.ok(sheets > 0 || styles === 1, 'the kit adopted its sheets or added one style')
  // Without constructable sheets (as here), the kit's one style carries the page's nonce.
  if (sheets === 0) assert.equal(root.querySelector('style').nonce, NONCE)
  assert.ok(styles <= 1 && root.querySelectorAll('link').length === 0, 'no other style or link')
  assert.ok(root.querySelector('[style]') === null, 'no style attribute')
  mounted.unmount()
})

test('9. price formatting and theme tokens match the host system', async () => {
  const mounted = await mount(product({ price: '68.1' }))
  await until(() => mounted.readied, 'ready')
  const dds = [...shadow(mounted).querySelectorAll('dd')].map((node) => node.textContent)
  assert.ok(dds.includes('€68.10'), `short decimal padded to two digits: ${dds.join(', ')}`)
  const css = readFileSync(bundle, 'utf8')
  assert.doesNotMatch(css, /--br-text|--br-border/, 'uses real host CSS tokens, not undefined --br-* fallbacks')
  mounted.unmount()
})

test('10. the payload: raw and gzip -9 sizes, the gzip under the guard', () => {
  const bytes = readFileSync(bundle)
  const gzip = gzipSync(bytes, { level: 9 }).length
  console.log(`product-sheet.js: ${bytes.length} bytes raw, ${gzip} bytes gzip -9 (guard ${GUARD})`)
  assert.ok(gzip <= GUARD, `${gzip} bytes gzip -9 is over the ${GUARD} guard`)
})
