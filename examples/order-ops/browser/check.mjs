// The showcase in a real browser: the built app, reset by its two commands, served on a free port,
// driven in Chromium. Not part of any `npm test`.
//
//   cargo build -p backroom-order-ops --features compat && cargo build -p backroom-cli
//   cd examples/order-ops/browser && npm ci && npx playwright install chromium && npm run check
//
// Runs, each on a fresh SQLite file and storage directory:
//   1. bytes     frozen mode: every module and stylesheet the page names has the recorded bytes
//   2. happy     the three flows end to end, current then frozen, the agent through the real CLI
//   3. csp       no violation on any page; every module under the page nonce; the policy's text
//   4. recovery  a failing, throwing or late module gives way to backroom's own UI
//   5. control   a broken board must fail run 2's check, with the specific failure
//
// `ORDER_OPS_BIN` and `BACKROOM_CLI_BIN` name the binaries (default: the workspace's
// `target/debug`); scratch goes under `$BACKROOM_SCRATCH` (default the system's temp directory).
// `--baseline <file>` checks the frozen bytes against a release's manifest instead of
// `compat.json` (`release-check.yml`); `--walkthrough` runs only run 2 in current mode, to record
// the walkthrough (`npm run walkthrough`). The report and the videos go to `report/`.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { SHOWCASE, REPO, BIN, CLI, REPORT, SCRATCH, POLICY, sha256, boot, person as signIn, api } from './harness.mjs'
import { describeHistory, documentHistories, notCustomThroughout } from './evidence.mjs'

const baselineAt = process.argv.indexOf('--baseline')
const BASELINE = baselineAt > 0 ? JSON.parse(readFileSync(process.argv[baselineAt + 1], 'utf8')) : null
const WALKTHROUGH_ONLY = process.argv.includes('--walkthrough')
const COMPAT = JSON.parse(readFileSync(join(SHOWCASE, 'compat/compat.json'), 'utf8')).consumers
/** The production SPA's deadline for a custom body: past it, backroom shows its own. */
const DEADLINE_MS = 3000
const OPS_FILES = { 'pricing.js': 'ops-pricing', 'board.js': 'ops-board', 'review.js': 'ops-review', 'composer.js': 'ops-compose' }
/** The end of the hand truck's sale in the walkthrough: a fixed day, so every run agrees. */
const SALE_ENDS = '2099-12-31'
const report = { candidate: git(['rev-parse', 'HEAD']), baseline: BASELINE ? { tag: BASELINE.tag, commit: BASELINE.commit } : null, runs: [], notes: [] }
let current = null
/** Records a step of the running run: what was checked and what it showed. */
const step = (text) => {
  current.steps.push(text)
  console.log(`  ${text}`)
}
/**
 * Records evidence of the running run, as data, for both reports: a module's URL and SHA-256,
 * a screen's body history per document, a move's requests and versions, an audit entry's people.
 * Nothing secret goes in (no cookie, token or nonce).
 */
const evidence = (kind, data) => {
  current.evidence.push({ kind, ...data })
}

function git(args) {
  try {
    return execFileSync('git', ['-C', REPO, ...args], { encoding: 'utf8' }).trim()
  } catch {
    return 'unknown'
  }
}

// ── Pages and evidence ────────────────────────────────────────────────────────────────────────


/**
 * The walkthrough's numbered steps (`### 3. Title` in `WALKTHROUGH.md`): each is the caption the
 * recording shows while the run checks that step.
 */
const SCENES = new Map([...readFileSync(join(SHOWCASE, 'WALKTHROUGH.md'), 'utf8').matchAll(/^### (\d+)\. (.+)$/gm)].map((found) => [Number(found[1]), `${found[1]}. ${found[2]}`]))

/**
 * Draws the current caption on every document of a recorded session. It sits under `<html>`,
 * outside every container the run asserts on, takes no pointer events, and is styled through
 * CSSOM only (`element.style`), which the page's `style-src` doesn't govern: a violation would
 * show in the evidence and fail the run.
 */
const CAPTION = `(() => {
  const draw = () => {
    const text = sessionStorage.getItem('order-ops-caption')
    if (!text || !document.documentElement) return
    let box = document.getElementById('order-ops-caption')
    if (!box) {
      box = document.createElement('div')
      box.id = 'order-ops-caption'
      Object.assign(box.style, { position: 'fixed', left: '0', right: '0', bottom: '0', zIndex: '2147483647', pointerEvents: 'none', padding: '10px 18px', background: 'rgba(15, 23, 42, 0.82)', color: '#fff', font: '600 17px system-ui, sans-serif' })
      document.documentElement.append(box)
    }
    box.textContent = text
  }
  window.__caption = draw
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', draw)
  else draw()
})()`

/** Shows walkthrough step `number` as the caption of a recorded session, from now on. */
async function scene(session, number) {
  if (!session.recorded) return
  const text = SCENES.get(number)
  assert.ok(text, `WALKTHROUGH.md has a step ${number}`)
  await session.page.evaluate((text) => {
    sessionStorage.setItem('order-ops-caption', text)
    window.__caption?.()
  }, text)
  const caption = session.page.locator('#order-ops-caption')
  await caption.waitFor()
  assert.equal(await caption.textContent(), text)
}

/** The recorded sessions, in the order they opened: the walkthrough's order. */
const recordings = []
const person = (browser, app, who, options) => signIn(browser, app, who, {
  ...options, violations: current.violations, caption: CAPTION, recordings,
})

/** The values `key`'s container showed on the current page, each once per stretch. */
async function bodyLog(page, key) {
  const all = await page.evaluate(() => window.__bodies)
  return all.filter(([name]) => name === key).map(([, value]) => value).filter((value, index, list) => value !== list[index - 1])
}
const waitBody = (page, key, value, timeout = DEADLINE_MS + 2000) =>
  page.waitForFunction(([key, value]) => window.__bodies.some(([name, body]) => name === key && body === value), [key, value], { timeout })

/** The custom body was chosen and stayed (`pending` → `custom`, never `native`). */
async function assertStayedCustom(page, key) {
  await waitBody(page, key, 'custom').catch(() => {})
  const log = await bodyLog(page, key)
  if (log.includes('native')) throw new Error(`fell back to native: ${key} went ${log.join(' → ')}`)
  if (log.at(-1) !== 'custom') throw new Error(`never became custom: ${key} went ${log.join(' → ')}`)
  assert.deepEqual(log, ['pending', 'custom'], `${key} went ${log.join(' → ')}`)
  return log
}

/** Where `session`'s history stands: a mark for `assertCustomThroughout`. */
const mark = (session) => session.bodies.length

/**
 * `key` stayed custom for its whole lifetime in `session` since `since`, across every document
 * it was shown in (see `customThroughout`). `savedTo` is the path of the record a save opened,
 * the one place a form's screen or group may be dismissed. Called after the last interaction the
 * screen must serve.
 */
function assertCustomThroughout(session, key, since, after, savedTo) {
  const histories = documentHistories(session.bodies.slice(since), key)
  assert.ok(histories.length > 0, `${key} was shown (${after})`)
  const shown = histories.map(describeHistory)
  const why = notCustomThroughout(histories, savedTo)
  assert.equal(why, null, `${key} stayed custom until ${after}: its documents went ${shown.join(' | ')}`)
  evidence('body', { who: session.who, screen: key, until: after, documents: shown })
  return shown
}

/** No CSP violation on the page so far. */
async function assertNoViolations(page, where) {
  const violations = await page.evaluate(() => window.__violations)
  assert.deepEqual(violations, [], `CSP violations on ${where}: ${violations.map((v) => `${v.directive} blocked ${v.blocked} (${v.source})`).join('; ')}`)
}

/** The bytes a module of `file` should have in this run: the served file's (current) or the recorded ones (frozen). */
function expectedSha(mode, file) {
  if (mode === 'current') return sha256(readFileSync(join(SHOWCASE, 'extensions/ops', file)))
  if (BASELINE) return BASELINE.files.find((entry) => entry.path.endsWith(`/ops/${file}`))?.sha256
  return COMPAT.find((entry) => entry.file === `ops/${file}`)?.sha256
}

/** The bytes a frozen previous consumer's module `name` should have: the release's or `compat.json`'s. */
function legacySha(name) {
  if (BASELINE) return BASELINE.files.find((entry) => entry.path.endsWith(`/${name}`))?.sha256
  return COMPAT.find((entry) => entry.label === 'previous consumer' && entry.file.endsWith(`/${name}`))?.sha256
}

/** Where `session`'s extension loads stand: a mark for `assertLoadedBytes`, so a document's loads are checked on their own. */
const loadMark = (session) => session.loads.length

/** The page received the expected bytes for `file`'s module, in the documents loaded since `since`. */
function assertLoadedBytes(session, mode, file, since = 0) {
  return assertServed(session, `ops/${file}`, expectedSha(mode, file), `${file} (${mode})`, since)
}

/** Every response for the module at `path` since `since` was a 200 with the bytes `want`; at least one came. */
function assertServed(session, path, want, what, since) {
  const entries = session.loads.slice(since).filter(({ url }) => url.split('?')[0].endsWith(`/${path}`))
  assert.ok(entries.length, `${what} was loaded`)
  assert.ok(want, `${what} has recorded bytes`)
  for (const { url, status, sha256 } of entries) {
    assert.equal(status, 200, `${url}'s status`)
    assert.equal(sha256, want, `${url}: ${what}'s bytes`)
    evidence('module', { who: session.who, file: path, url, status, sha256 })
  }
  return want
}

/** The id of the order numbered `number`. */
async function orderId(page, number) {
  const reply = await api(page, 'GET', `/resources/orders?filter[number][eq]=${number}`)
  assert.equal(reply.status, 200)
  assert.equal(reply.body.data.length, 1, number)
  return reply.body.data[0].id
}

/** Waits for the next reply to `method` on a path matching `pattern`, while `act` runs. */
async function replyTo(page, method, pattern, act) {
  const [response] = await Promise.all([page.waitForResponse((r) => r.request().method() === method && pattern.test(new URL(r.url()).pathname)), act()])
  let sent = null
  try {
    sent = response.request().postDataJSON()
  } catch {
    // A multipart body (an upload).
  }
  return { status: response.status(), body: await response.json().catch(() => null), sent }
}

/** Clicks the open dialog's submit button `label`. */
async function runDialog(page, label) {
  const dialog = page.locator('[role=dialog]')
  await dialog.waitFor()
  await dialog.locator('button[type=submit]', { hasText: label }).click()
}

/** An action's dialog closes after its run, and a toast says how it ended. */
async function dialogClosed(page, outcome) {
  await page.locator('[role=dialog]').waitFor({ state: 'hidden' })
  await page.locator('[role=status]', { hasText: outcome }).first().waitFor()
}

const lane = (page, status) => page.locator(`ops-board section[data-lane="${status}"]`)
/**
 * Drags the card of `id` onto lane `status` with the drag events a pointer drag fires, on those
 * two elements: a drag by mouse coordinates can start on a neighbour when the board redraws.
 */
async function drag(page, id, status) {
  const transfer = await page.evaluateHandle(() => new DataTransfer())
  await card(page, id).dispatchEvent('dragstart', { dataTransfer: transfer })
  await lane(page, status).dispatchEvent('dragenter', { dataTransfer: transfer })
  await lane(page, status).dispatchEvent('dragover', { dataTransfer: transfer })
  await lane(page, status).dispatchEvent('drop', { dataTransfer: transfer })
  await card(page, id).dispatchEvent('dragend', { dataTransfer: transfer })
}
const card = (page, id) => page.locator(`ops-board article[data-id="${id}"]`)
/** The board's next list read, while `act` runs: its versions by row. */
const listRead = (page, act) => replyTo(page, 'GET', /\/admin\/api\/v2\/resources\/orders$/, act)

// ── Flows ─────────────────────────────────────────────────────────────────────────────────────

/**
 * The product form's row: Pricing beside Inventory on a wide screen, stacked on a phone. In a
 * session of its own, so the recording never shows the resize.
 */
async function checkPricingRow(browser, app, productId) {
  const viewer = await person(browser, app, 'ada')
  try {
    const since = mark(viewer)
    await viewer.page.goto(`/admin/resources/products/records/${productId}/edit`)
    await assertStayedCustom(viewer.page, 'group:pricing')
    const pricing = viewer.page.locator('[data-form-element="pricing"]')
    const inventory = viewer.page.getByText('Inventory', { exact: true })
    const boxes = async () => [await pricing.boundingBox(), await inventory.boundingBox()]
    const [wide, wideStock] = await boxes()
    assert.ok(wideStock.x >= wide.x + wide.width - 1, `at 1280 px Inventory sits right of Pricing (${JSON.stringify({ wide, wideStock })})`)
    assert.ok(wideStock.y < wide.y + wide.height, 'at 1280 px they share the row')
    await viewer.page.setViewportSize({ width: 375, height: 800 })
    await viewer.page.waitForFunction(() => window.innerWidth === 375)
    const [narrow, narrowStock] = await boxes()
    assert.ok(narrowStock.y >= narrow.y + narrow.height - 1, `at 375 px Inventory comes below Pricing (${JSON.stringify({ narrow, narrowStock })})`)
    assertCustomThroughout(viewer, 'group:pricing', since, 'the resize to 375 px')
    step('pricing: beside Inventory at 1280 px, above it at 375 px, custom throughout')
  } finally {
    await viewer.context.close()
  }
}

/** Flow 1: the pricing group (Ada) and the composer (Ben), with its 422, an upload and a save. */
async function flowCompose(browser, app, { video }) {
  const ada = await person(browser, app, 'ada', { video })
  const products = await api(ada.page, 'GET', '/resources/products?filter[sku][eq]=OPS-008')
  const productId = products.body.data[0].id
  await scene(ada, 1)
  const pricingSince = mark(ada)
  await ada.page.goto(`/admin/resources/products/records/${productId}/edit`)
  await assertStayedCustom(ada.page, 'group:pricing')
  assertLoadedBytes(ada, app.mode, 'pricing.js')
  const price = await ada.page.locator('ops-pricing [data-field="price"]').inputValue()
  await ada.page.locator('ops-pricing [data-part="percent"]').fill('10')
  await ada.page.locator('ops-pricing [data-field="sale_ends_on"]').fill(SALE_ENDS)
  const saved = await replyTo(ada.page, 'PATCH', new RegExp(`/resources/products/records/${productId}$`), () => ada.page.getByRole('button', { name: 'Save changes', exact: true }).click())
  assert.equal(saved.status, 200, JSON.stringify(saved.body))
  assert.equal(Number(price), 189, 'the hand truck\'s seeded price')
  assert.equal(String(saved.sent.sale_price), '170.10', 'the sale price the "% off" worked out is in the PATCH body')
  assert.equal(saved.sent.sale_ends_on, SALE_ENDS, 'the end date Ada set is in the PATCH body')
  // The sale takes effect: an order for one hand truck, planned and not created, totals 170.10.
  const planned = await api(ada.page, 'POST', '/resources/orders/dry-run', { product_id: productId, quantity: 1, warehouse: 'ams', customer: 'Sale check' })
  assert.equal(planned.status, 200, JSON.stringify(planned.body))
  const total = planned.body.changes.find((change) => change.field === 'total_cents')?.after
  assert.equal(total, 17010, `an order of one hand truck totals 170.10 on sale (${total})`)
  evidence('price', { sku: 'OPS-008', price, sale_price: String(saved.sent.sale_price), sale_ends_on: saved.sent.sale_ends_on, one_unit_total_cents: total })
  step(`pricing: ${price} less 10 % → sale_price ${saved.sent.sale_price}, ending ${SALE_ENDS}, in the PATCH body (Ada, OPS-008); an order of one plans a total of 170.10`)
  step(`pricing: custom until the save (${assertCustomThroughout(ada, 'group:pricing', pricingSince, 'the save', `/admin/resources/products/records/${productId}`).join(' | ')})`)
  await checkPricingRow(browser, app, productId)
  await assertNoViolations(ada.page, 'the product edit')
  await checkScripts(ada.page, ['ops-pricing'])

  const ben = await person(browser, app, 'ben', { video })
  await scene(ben, 2)
  const composerSince = mark(ben)
  await ben.page.goto('/admin/resources/orders/new')
  await assertStayedCustom(ben.page, 'screen:create')
  assertLoadedBytes(ben, app.mode, 'composer.js')
  const page = ben.page
  // The claimed fields are the composer's: backroom draws none of them while it is custom.
  const native = await page.evaluate(() => [...document.querySelectorAll('form label')].filter((label) => !label.closest('[data-screen]')).map((label) => label.textContent.trim()))
  assert.ok(!native.some((text) => /^(Product|Quantity|Warehouse)/.test(text)), `no native claimed control: ${native.join(', ')}`)
  await page.locator('ops-compose [data-field="product_id"]').fill('Pallet')
  await page.locator('ops-compose li[role=option]', { hasText: 'Pallet jack' }).dispatchEvent('mousedown')
  await page.locator('ops-compose [data-field="quantity"]').fill('80')
  await page.locator('ops-compose [data-field="warehouse"] option[value="ams"]').waitFor({ state: 'attached' })
  await page.locator('ops-compose [data-field="warehouse"]').selectOption('ams')
  await page.locator('input[name=customer]').fill('North Logistics')
  // The delivery note takes PDFs too, so backroom shows the upload by name, without a picture.
  const uploaded = await replyTo(page, 'POST', /\/uploads?$/, () => page.locator('input[type=file]').first().setInputFiles(join(SHOWCASE, 'samples/delivery-note-OP-1006.png')))
  assert.ok(uploaded.status < 300, `the upload: ${uploaded.status}`)
  await page.getByText('delivery-note-OP-1006.png').first().waitFor()
  step('composer: the delivery note uploaded through the native file input')
  await scene(ben, 3)
  const refused = await replyTo(page, 'POST', /\/admin\/api\/v2\/resources\/orders$/, () => page.getByRole('button', { name: /^Create\b/ }).click())
  assert.equal(refused.status, 422, JSON.stringify(refused.body))
  await page.waitForFunction(() => document.querySelector('ops-compose')?.shadowRoot?.activeElement?.dataset?.field === 'quantity')
  await page.locator('ops-compose .problems', { hasText: 'Problems: Quantity' }).waitFor()
  step('composer: quantity 80 → 422 on quantity, focus in the composer\'s input, "Problems: Quantity"')
  await scene(ben, 4)
  await page.locator('ops-compose [data-field="quantity"]').fill('2')
  const created = await replyTo(page, 'POST', /\/admin\/api\/v2\/resources\/orders$/, () => page.getByRole('button', { name: /^Create\b/ }).click())
  assert.equal(created.status, 201, JSON.stringify(created.body))
  assert.equal(created.sent.quantity, 2)
  assert.equal(created.sent.warehouse, 'ams')
  assert.ok(created.sent.product_id, 'the product the composer chose')
  const id = created.body.data.id
  const reread = await api(page, 'GET', `/resources/orders/records/${id}`)
  assert.equal(reread.body.data.status, 'pending')
  assert.equal(reread.body.data.total_cents, 69800)
  assert.equal(reread.body.data.delivery_note?.type, 'image/png')
  step(`composer: POST holds product, quantity 2 and warehouse ams → ${reread.body.data.number}, pending, total 698.00, the note attached`)
  step(`composer: custom through the 422, the correction and the create (${assertCustomThroughout(ben, 'screen:create', composerSince, 'the create', `/admin/resources/orders/records/${id}`).join(' | ')})`)
  await assertNoViolations(page, 'the create form')
  await checkScripts(page, ['ops-compose'])
  return [ada, ben]
}

/** Flow 2: Dina's board: a dragged confirm, a keyboard dispatch, a stale card. */
async function flowBoard(browser, app, { video, ada }) {
  const dina = await person(browser, app, 'dina', { video })
  const page = dina.page
  const moves = actionLog(page)
  const ids = {}
  for (const number of ['OP-1003', 'OP-1004', 'OP-1005']) ids[number] = await orderId(page, number)
  await scene(dina, 5)
  const boardSince = mark(dina)
  // Through the sidebar, as a person gets there: its link is the resource's home, so a default
  // view or grouping on Orders would open a narrowed or grouped list here instead of the board.
  const boardLoads = loadMark(dina)
  await page.goto('/admin')
  const first = await listRead(page, () => page.getByRole('link', { name: 'Orders', exact: true }).filter({ visible: true }).first().click())
  await assertStayedCustom(page, 'screen:index')
  assertLoadedBytes(dina, app.mode, 'board.js', boardLoads)
  const opened = new URL(page.url())
  assert.equal(`${opened.pathname}${opened.search}`, '/admin/resources/orders', 'the sidebar opens Orders on the whole list')
  const lanes = await page.locator('ops-board section[data-lane]').evaluateAll((sections) => sections.map((section) => section.dataset.lane))
  assert.deepEqual(lanes, ['pending', 'confirmed', 'dispatched', 'cancelled'])
  const counts = await page.locator('ops-board section[data-lane] .count').allTextContents()
  assert.equal(counts.reduce((sum, count) => sum + Number.parseInt(count, 10), 0), first.body.data.length, 'every order of the page sits in a lane')
  step(`board: four lanes (${counts.join(', ')}), opened from the sidebar`)

  // The completed move, by drag.
  const version = first.body.versions[ids['OP-1003']]
  const ran = replyTo(page, 'POST', /\/actions\/confirm$/, async () => {
    await drag(page, ids['OP-1003'], 'confirmed')
    await runDialog(page, 'Confirm')
  })
  const confirmRun = await ran
  assert.deepEqual(confirmRun.sent.expected_versions, { [ids['OP-1003']]: version })
  assert.equal(confirmRun.body.status, 'completed')
  await dialogClosed(page, 'Updated 1.')
  await lane(page, 'confirmed').locator(`article[data-id="${ids['OP-1003']}"]`).waitFor()
  assertMoveVersions(moves, { action: 'confirm', id: ids['OP-1003'], read: version, dry: true, outcome: confirmRun.body.status })
  await assertMoveRecord(ada, dina, { number: 'OP-1003', id: ids['OP-1003'], status: 'confirmed', pending: [], action: 'confirm', event: 'action.executed' })
  step(`board: OP-1003 dragged to Confirmed → run with expected_versions {${ids['OP-1003']}: ${version}}, completed, the card in Confirmed after the re-read; the record is confirmed, nothing waits on it, and the audit has Dina's confirm`)

  // The pending move, by keyboard.
  await scene(dina, 6)
  const reloadLoads = loadMark(dina)
  const before = await listRead(page, () => page.reload())
  await waitBody(page, 'screen:index', 'custom')
  assertLoadedBytes(dina, app.mode, 'board.js', reloadLoads)
  await page.locator(`ops-board [aria-label="Dispatch OP-1004"]`).focus()
  const pending = await replyTo(page, 'POST', /\/actions\/dispatch$/, async () => {
    await page.keyboard.press('Enter')
    await runDialog(page, 'Request approval')
  })
  assert.deepEqual(pending.sent.expected_versions, { [ids['OP-1004']]: before.body.versions[ids['OP-1004']] })
  assert.equal(pending.body.status, 'pending_approval')
  await page.locator('ops-board .receipts', { hasText: 'Waiting for approval: OP-1004' }).waitFor()
  await dialogClosed(page, 'sent for approval')
  await lane(page, 'confirmed').locator(`article[data-id="${ids['OP-1004']}"]`).waitFor()
  assertMoveVersions(moves, { action: 'dispatch', id: ids['OP-1004'], read: before.body.versions[ids['OP-1004']], dry: true, outcome: pending.body.status })
  await assertMoveRecord(ada, dina, { number: 'OP-1004', id: ids['OP-1004'], status: 'confirmed', pending: ['dispatch'], action: 'dispatch', event: 'approval.requested' })
  step('board: Dispatch OP-1004 by keyboard → pending_approval, "Waiting for approval: OP-1004", the card stays in Confirmed; the record is still confirmed, its one pending request is the dispatch, and the audit has Dina\'s request')

  // The stale card: Sam edits OP-1005's notes after Dina's page read it. The edit changes its
  // version but leaves the move allowed; a cancelled card would be refused before its version
  // is compared (403, "Not moved (unavailable)").
  const sam = await person(browser, app, 'sam', { video })
  await scene(dina, 7)
  await scene(sam, 7)
  const edited = await api(sam.page, 'PATCH', `/resources/orders/records/${ids['OP-1005']}`, { notes: 'Call before delivery.' })
  assert.equal(edited.status, 200, JSON.stringify(edited.body))
  // The first dispatch request the move sends. Dispatch previews, so it is the dry run, which
  // the stale version refuses before any run can go out.
  const sent = page.waitForResponse((r) => r.request().method() === 'POST' && /\/actions\/dispatch(\/dry-run)?$/.test(new URL(r.url()).pathname))
  const reread = page.waitForResponse((r) => r.request().method() === 'GET' && /\/admin\/api\/v2\/resources\/orders$/.test(new URL(r.url()).pathname))
  await drag(page, ids['OP-1005'], 'dispatched')
  const dialog = page.locator('[role=dialog]')
  // A dialog that never opens is fine when the request went out on its own. An open dialog may
  // still send it on its own (its preview), whose refusal leaves the submit button disabled: click
  // only when the button is enabled before the request goes out.
  const early = await Promise.race([sent, dialog.waitFor().then(() => null, () => null)])
  const submit = dialog.locator('button[type=submit]:enabled', { hasText: 'Request approval' })
  const response =
    early ??
    (await Promise.race([sent, submit.waitFor().then(() => null, () => null)])) ??
    (await Promise.all([sent, submit.click()]))[0]
  assert.ok(new URL(response.url()).pathname.endsWith('/actions/dispatch/dry-run'), `the stale move's first request is the dispatch dry run, not ${new URL(response.url()).pathname}`)
  const stale = { status: response.status(), body: await response.json(), sent: response.request().postDataJSON() }
  assert.equal(stale.status, 409, JSON.stringify(stale.body))
  assert.equal(stale.body.error.code, 'stale_context')
  const read = stale.sent.expected_versions[ids['OP-1005']]
  assert.deepEqual(Object.keys(stale.sent.expected_versions), [String(ids['OP-1005'])])
  assert.equal(read, before.body.versions[ids['OP-1005']], 'the stale move carries the version the page read before Sam\'s edit')
  const again = await (await reread).json()
  assert.notEqual(again.versions[ids['OP-1005']], read, 'the re-read carries the edited version')
  if (await dialog.isVisible()) await page.keyboard.press('Escape')
  await page.locator('ops-board .line', { hasText: 'Not moved (stale): OP-1005' }).waitFor()
  await lane(page, 'confirmed').locator(`article[data-id="${ids['OP-1005']}"]`).waitFor()
  assertMoveVersions(moves, { action: 'dispatch', id: ids['OP-1005'], read, dry: true, ran: false, outcome: `${stale.status} ${stale.body.error.code}` })
  await assertMoveRecord(ada, dina, { number: 'OP-1005', id: ids['OP-1005'], status: 'confirmed', pending: [], action: 'dispatch', event: null })
  step(`board: Sam edits OP-1005's notes; Dina drags it to Dispatched → the dispatch dry run answers 409 stale_context and no run follows, "Not moved (stale): OP-1005", the page re-read with its new version, the card still in Confirmed; the record is confirmed with nothing pending and no dispatch in its audit`)
  step(`board: custom through every move and the reload (${assertCustomThroughout(dina, 'screen:index', boardSince, 'the stale card').join(' | ')})`)
  await assertNoViolations(page, 'the board')
  await checkScripts(page, ['ops-board'])
  return [dina, sam]
}

/** Every action request `page` sends from now on: its action, whether a dry run, and its body. */
function actionLog(page) {
  const log = []
  page.on('request', (request) => {
    const found = request.method() === 'POST' && new URL(request.url()).pathname.match(/\/actions\/([^/]+)(\/dry-run)?$/)
    if (found) log.push({ action: found[1], dry: Boolean(found[2]), body: request.postDataJSON() })
  })
  return log
}

/**
 * The move of `action` on record `id` sent its dry run (when `dry`) and its run, each with the
 * version the page read and nothing else; records both. `ran` is false for a move whose dry run
 * was refused, so no run went out.
 */
function assertMoveVersions(log, { action, id, read, dry, ran = true, outcome }) {
  const sent = log.filter((entry) => entry.action === action && entry.body?.target_ids?.includes(String(id)))
  const dryRuns = sent.filter((entry) => entry.dry)
  const runs = sent.filter((entry) => !entry.dry)
  const want = { [id]: read }
  if (dry) {
    assert.equal(dryRuns.length, 1, `${action} ${id}: one dry run (${dryRuns.length})`)
    assert.deepEqual(dryRuns[0].body.expected_versions, want, `${action} ${id}: the dry run carries the version the page read`)
  } else {
    assert.equal(dryRuns.length, 0, `${action} ${id}: no dry run (the action has no preview)`)
  }
  assert.equal(runs.length, ran ? 1 : 0, `${action} ${id}: ${ran ? 'one run' : 'no run'} (${runs.length})`)
  if (ran) assert.deepEqual(runs[0].body.expected_versions, want, `${action} ${id}: the run carries the version the page read`)
  evidence('move', {
    action,
    id: String(id),
    read,
    dry_run: dryRuns[0]?.body.expected_versions ?? null,
    run: runs[0]?.body.expected_versions ?? null,
    outcome,
  })
}

/**
 * What a board move left on its record, as Ada reads it: the status, the actions of the requests
 * still waiting on it, and the audit entry `event` for `action` by Dina, a person (`null`: no
 * entry for `action` at all). Recorded for both reports.
 */
async function assertMoveRecord(ada, dina, { number, id, status, pending, action, event }) {
  const record = await api(ada.page, 'GET', `/resources/orders/records/${id}`)
  assert.equal(record.status, 200, JSON.stringify(record.body))
  assert.equal(record.body.data.status, status, `${number}'s status`)
  const approvals = await api(ada.page, 'GET', '/approvals?status=pending')
  assert.equal(approvals.status, 200, JSON.stringify(approvals.body))
  const waiting = approvals.body.data.filter((approval) => approval.target_ids.includes(String(id))).map((approval) => approval.action_name)
  assert.deepEqual(waiting, pending, `${number}'s pending requests`)
  const trail = await auditOf(ada, id)
  const entries = trail.filter((entry) => entry.action_name === action)
  let audit = null
  if (event === null) {
    assert.deepEqual(entries.map((entry) => entry.event), [], `${number}'s audit has no ${action}: ${JSON.stringify(entries)}`)
  } else {
    assert.deepEqual(entries.map((entry) => entry.event), [event], `${number}'s audit for ${action}: ${JSON.stringify(trail.map((entry) => [entry.event, entry.action_name]))}`)
    const [entry] = entries
    assert.equal(entry.actor_id, dina.actor, `${number}: Dina's ${action}`)
    assert.equal(entry.actor_kind, 'human', `${number}: ${action} by a person`)
    audit = { event: entry.event, outcome: entry.outcome, by: entry.actor_id, kind: entry.actor_kind }
  }
  evidence('record', { number, id: String(id), status: record.body.data.status, pending: waiting, action, audit })
}

/** Sam approves request `approval` in the SPA; the run's reply. */
async function approve(sam, approval) {
  await sam.page.goto(`/admin/approvals/${approval}`)
  const decided = await replyTo(sam.page, 'POST', new RegExp(`/approvals/${approval}/approve$`), () => sam.page.getByRole('button', { name: 'Approve and run' }).click())
  assert.equal(decided.status, 200, JSON.stringify(decided.body))
  return decided
}

/** The pending request for `action` on record `id`, as `session` sees the approvals. */
async function pendingRequest(session, action, id) {
  const list = await api(session.page, 'GET', '/approvals?status=pending')
  const found = list.body.data.find((approval) => approval.action_name === action && approval.target_ids.includes(String(id)))
  assert.ok(found, `a pending ${action} request on ${id}`)
  return found
}

/**
 * The record's audit trail as Ada reads it: event, outcome, actor kind and id, fields. Every entry
 * must be about the record, so a filter the API ignored can't pass another record's trail off as
 * this one's.
 */
async function auditOf(ada, id) {
  const reply = await api(ada.page, 'GET', `/audit?resource=orders&record=${id}`)
  assert.equal(reply.status, 200, JSON.stringify(reply.body))
  const others = reply.body.data.filter((entry) => entry.subject_id !== String(id))
  assert.deepEqual(others.map((entry) => [entry.event, entry.subject_id]), [], `order ${id}'s audit holds only its own entries`)
  return reply.body.data
}

/** Flow 3: Dina's dispatch from the review, Sam's approval, Ada's view; then the agent's. */
async function flowReview(browser, app, sessions, { video }) {
  const dina = sessions.dina
  const sam = sessions.sam
  const page = dina.page
  const id = await orderId(page, 'OP-1006')
  await scene(dina, 8)
  const reviewSince = mark(dina)
  const moves = actionLog(page)
  const recordRead = page.waitForResponse((response) => response.request().method() === 'GET' && new URL(response.url()).pathname === `/admin/api/v2/resources/orders/records/${id}`)
  await page.goto(`/admin/resources/orders/records/${id}`)
  const reviewRead = (await (await recordRead).json()).version
  assert.ok(reviewRead, 'the review read the record\'s version')
  await assertStayedCustom(page, 'screen:detail')
  assertLoadedBytes(dina, app.mode, 'review.js')
  await page.locator('ops-review', { hasText: 'No delivery note you can open.' }).waitFor()
  assert.equal(await page.locator('ops-review img').count(), 0)
  const asked = await replyTo(page, 'POST', /\/actions\/dispatch$/, async () => {
    await page.locator('ops-review button', { hasText: 'Dispatch' }).click()
    await runDialog(page, 'Request approval')
  })
  assert.equal(asked.body.status, 'pending_approval')
  assertMoveVersions(moves, { action: 'dispatch', id, read: reviewRead, dry: true, outcome: asked.body.status })
  await dialogClosed(page, 'sent for approval')
  await page.locator('ops-review', { hasText: '1 request waits.' }).waitFor()
  step('review: Dina sees no note; Dispatch → pending_approval, "1 request waits."')
  step(`review: custom for Dina through the request (${assertCustomThroughout(dina, 'screen:detail', reviewSince, 'the request').join(' | ')})`)

  const request = await pendingRequest(sam, 'dispatch', id)
  await scene(sam, 9)
  await approve(sam, request.id)
  const after = await api(sam.page, 'GET', `/resources/orders/records/${id}`)
  assert.equal(after.body.data.status, 'dispatched')
  step('review: Sam approves in Approvals → OP-1006 dispatched')

  const ada = sessions.ada
  await scene(ada, 10)
  const adaSince = mark(ada)
  await ada.page.goto(`/admin/resources/orders/records/${id}`)
  await waitBody(ada.page, 'screen:detail', 'custom')
  const image = ada.page.locator('ops-review img')
  await image.waitFor()
  await ada.page.waitForFunction(() => document.querySelector('ops-review')?.shadowRoot?.querySelector('img')?.naturalWidth > 0)
  const note = await ada.page.request.get(await image.getAttribute('src'))
  assert.equal(note.status(), 200)
  assert.equal(note.headers()['content-security-policy'], "sandbox; default-src 'none'")
  const trail = await auditOf(ada, id)
  const requested = trail.find((entry) => entry.event === 'approval.requested' && entry.action_name === 'dispatch')
  const executed = trail.find((entry) => entry.event === 'approval.executed' && entry.action_name === 'dispatch')
  assert.ok(requested && executed, JSON.stringify(trail.map((entry) => entry.event)))
  // By person: Dina asked, Sam approved and ran it.
  assert.equal(requested.actor_id, dina.actor, 'Dina requested the dispatch')
  assert.equal(executed.requested_by_id, dina.actor, 'the run names Dina as its requester')
  assert.equal(executed.approved_by_id, sam.actor, 'the run names Sam as its approver')
  assert.equal(executed.actor_id, sam.actor, 'Sam\'s approval ran it')
  evidence('audit', { record: String(id), action: 'dispatch', requested: { event: requested.event, by: requested.actor_id }, executed: { event: executed.event, by: executed.actor_id, requested_by: executed.requested_by_id, approved_by: executed.approved_by_id } })
  step(`review: Ada sees the note (the file's 200 keeps "sandbox; default-src 'none'"); the audit has ${requested.event} by Dina (${dina.actor}) and ${executed.event} requested by Dina, approved by Sam (${sam.actor})`)
  step(`review: custom for Ada through the note and the audit (${assertCustomThroughout(ada, 'screen:detail', adaSince, 'the audit').join(' | ')})`)
  await assertNoViolations(ada.page, 'the review')
  await checkScripts(ada.page, ['ops-review'])

  // The agent, through the real CLI.
  const agentId = await orderId(page, 'OP-1007')
  const token = app.command('backroom:token', 'agent:ops-assistant', '--role', 'dispatcher').match(/bkrm_[A-Za-z0-9_-]+/)?.[0]
  assert.ok(token, 'a token')
  const cli = (...args) => {
    try {
      return { code: 0, out: execFileSync(CLI, ['--json', ...args], { env: { ...process.env, BACKROOM_URL: app.base, BACKROOM_TOKEN: token, BACKROOM_PROFILE: '', HOME: app.dir }, encoding: 'utf8' }) }
    } catch (error) {
      return { code: error.status, out: `${error.stdout}${error.stderr}` }
    }
  }
  assert.equal(cli('update', 'orders', String(agentId), '--data', '{"notes":"Dock 4 after 14:00"}').code, 0)
  const status = cli('update', 'orders', String(agentId), '--data', '{"status":"dispatched"}')
  assert.equal(status.code, 3, status.out)
  assert.match(status.out, /Status/)
  const quantity = cli('update', 'orders', String(agentId), '--data', '{"quantity":5}')
  assert.equal(quantity.code, 3, quantity.out)
  assert.match(quantity.out, /Quantity/)
  const run = cli('run', 'orders', 'dispatch', '--target', String(agentId))
  assert.equal(run.code, 6, run.out)
  step('agent: the note saved (0); status and quantity refused (3, naming each); dispatch waits for approval (6)')
  const agentRequest = await pendingRequest(sam, 'dispatch', agentId)
  await scene(sam, 11)
  await approve(sam, agentRequest.id)
  const done = await api(ada.page, 'GET', `/resources/orders/records/${agentId}`)
  assert.equal(done.body.data.status, 'dispatched')
  assert.equal(done.body.data.notes, 'Dock 4 after 14:00')
  const agentTrail = await auditOf(ada, agentId)
  const agentRun = agentTrail.find((entry) => entry.event === 'approval.executed' && entry.action_name === 'dispatch')
  assert.ok(agentRun, JSON.stringify(agentTrail.map((entry) => [entry.event, entry.action_name])))
  assert.equal(agentRun.requested_by_id, 'agent:ops-assistant', 'the agent the token names requested it')
  assert.equal(agentRun.requested_by_kind, 'agent', 'its requester is an agent')
  assert.equal(agentRun.approved_by_id, sam.actor, 'Sam approved the agent\'s dispatch')
  assert.equal(agentRun.actor_id, sam.actor, 'Sam\'s approval ran it')
  evidence('audit', { record: String(agentId), action: 'dispatch', executed: { event: agentRun.event, by: agentRun.actor_id, requested_by: agentRun.requested_by_id, requested_by_kind: agentRun.requested_by_kind, approved_by: agentRun.approved_by_id } })
  const denied = agentTrail.filter((entry) => entry.outcome === 'denied').map((entry) => JSON.stringify(entry.after ?? entry))
  assert.ok(denied.some((text) => text.includes('status')) && denied.some((text) => text.includes('quantity')), `the refusals, each naming its field: ${denied.join(' ')}`)
  step('agent: Sam approves; OP-1007 dispatched with the note; the audit has both refusals, each naming its field')
}

/**
 * Run 3: each loaded module is a nonced `type="module"` script and defines its tag, and the page
 * fetched no extension module that none of its scripts names: an entry that imports another
 * entry loads it a second time, under another URL.
 */
async function checkScripts(page, tags) {
  const found = await page.evaluate((tags) => {
    const app = document.querySelector('script[src*="/vendor/backroom/app/"]')
    const scripts = [...document.querySelectorAll('script[src*="/vendor/backroom/ext/"]')]
    const local = (src) => {
      const url = new URL(src, location.href)
      return url.pathname + url.search
    }
    return {
      nonce: app?.nonce ?? null,
      scripts: scripts.map((script) => ({ src: script.getAttribute('src'), url: local(script.getAttribute('src')), type: script.type, nonce: script.nonce })),
      fetched: window.__modules,
      defined: Object.fromEntries(tags.map((tag) => [tag, Boolean(customElements.get(tag))])),
    }
  }, tags)
  assert.ok(found.fetched.length > 0, 'the document recorded the modules it fetched')
  const named = new Set(found.scripts.map((script) => script.url))
  const unnamed = found.fetched.filter((url) => !named.has(url))
  assert.deepEqual(unnamed, [], `modules no script of the page names (imported by another module): ${unnamed.join(', ')}`)
  assert.ok(found.nonce, 'the page\'s own script carries a nonce')
  assert.ok(found.scripts.length > 0, 'a module script')
  for (const script of found.scripts) {
    assert.equal(script.type, 'module', script.src)
    assert.equal(script.nonce, found.nonce, `${script.src} carries the page nonce`)
  }
  for (const tag of tags) assert.ok(found.defined[tag], `${tag} is defined`)
}

// ── Runs ──────────────────────────────────────────────────────────────────────────────────────

async function run(name, work) {
  current = { name, steps: [], evidence: [], ok: false, violations: [] }
  report.runs.push(current)
  console.log(`run ${name}`)
  const started = Date.now()
  try {
    await work()
    // Every page of every session in the run, the ones no step looked at included.
    const seen = current.violations.map((v) => `${v.directive} blocked ${v.blocked} (${v.source}) on ${v.page} as ${v.who}`)
    assert.deepEqual(seen, [], `CSP violations in this run: ${seen.join('; ')}`)
    current.ok = true
  } catch (error) {
    current.error = String(error?.stack ?? error)
    console.error(current.error)
  } finally {
    current.seconds = Math.round((Date.now() - started) / 100) / 10
  }
}

async function closeAll(sessions) {
  for (const session of Object.values(sessions)) await session.context.close()
}

/** Run 1: in frozen mode, every module and stylesheet the bootstrap names has the frozen bytes. */
async function runBytes(browser) {
  const app = await boot('frozen')
  try {
    const ben = await person(browser, app, 'ben')
    const response = await ben.page.goto('/admin')
    const html = await response.text()
    const boot = JSON.parse(html.match(/id="backroom-bootstrap">([^<]*)</)[1])
    const eager = [...html.matchAll(/<script type="module" async src="([^"]+)"/g)].map((found) => found[1].replaceAll('&amp;', '&'))
    const urls = [...eager, ...boot.extensions.flatMap((extension) => [...(extension.stylesheets ?? []), ...(extension.lazy ?? []).map((entry) => entry.url)])]
    const expected = BASELINE ? BASELINE.files : COMPAT.map((entry) => ({ path: entry.file, sha256: entry.sha256 }))
    for (const url of urls) {
      const name = url.split('?')[0].split('/').pop()
      const want = expected.find((entry) => entry.path.endsWith(`/${name}`))
      assert.ok(want, `${url} is a frozen file`)
      const served = await ben.page.request.get(url)
      assert.equal(served.status(), 200, url)
      const got = sha256(await served.body())
      assert.equal(got, want.sha256, `${url} has the frozen bytes`)
      evidence('module', { file: want.path, url, status: served.status(), sha256: got })
    }
    assert.equal(urls.length, expected.length, `every frozen file is served: ${urls.join(', ')}`)
    step(`${urls.length} modules and stylesheets, each with its recorded SHA-256 (${BASELINE ? `baseline ${BASELINE.tag}` : 'compat.json'})`)
    await ben.context.close()
  } finally {
    app.stop()
  }
}

/** Run 2 (and 3 alongside it): the flows in `mode`. */
async function runHappy(browser, mode) {
  const app = await boot(mode)
  const sessions = {}
  try {
    // The CSP header of the panel's page, with the nonce its own script carries.
    const probe = await person(browser, app, 'ben')
    const page = await probe.page.goto('/admin')
    const header = page.headers()['content-security-policy']
    const nonce = /'nonce-([^']+)'/.exec(header)?.[1]
    assert.equal(header, POLICY(nonce))
    assert.equal(await probe.page.evaluate(() => document.querySelector('script[src*="/vendor/backroom/app/"]').nonce), nonce)
    step('csp: the page\'s policy is the app\'s, with its nonce, and the app\'s script carries that nonce')
    await probe.context.close()

    const differs = Object.keys(OPS_FILES).filter((file) => expectedSha('frozen', file) !== expectedSha('current', file))
    const video = mode === 'current'
    if (mode === 'current' || differs.length) {
      const [ada, ben] = await flowCompose(browser, app, { video })
      Object.assign(sessions, { ada, ben })
      const [dina, sam] = await flowBoard(browser, app, { video, ada })
      Object.assign(sessions, { dina, sam })
      await flowReview(browser, app, sessions, { video })
    }
    if (mode === 'frozen') {
      for (const [file, tag] of Object.entries(OPS_FILES)) {
        if (!differs.includes(file)) step(`${tag}: identical to current (${expectedSha('current', file)}), covered by the current run`)
      }
      sessions.ben ??= await person(browser, app, 'ben')
      await flowLegacy(app, sessions.ben)
    }
    for (const session of Object.values(sessions)) await assertNoViolations(session.page, `${session.who}'s last page`)
  } finally {
    await closeAll(sessions)
    app.stop()
  }
}

/** Frozen mode: Ben types in the two legacy field elements and saves. */
async function flowLegacy(app, ben) {
  const page = ben.page
  const id = await orderId(page, 'OP-1001')
  const since = loadMark(ben)
  await page.goto(`/admin/resources/orders/records/${id}/edit`)
  await page.locator('note-field').waitFor()
  // `delegatesFocus`: a click on the element lands in its input.
  await page.locator('note-field').click()
  assert.equal(await page.evaluate(() => document.activeElement?.tagName), 'NOTE-FIELD')
  await page.keyboard.type('Ring at the back door')
  await page.locator('consumer-field input').first().fill('PO-7781')
  const saved = await replyTo(page, 'PATCH', new RegExp(`/resources/orders/records/${id}$`), () => page.getByRole('button', { name: 'Save changes', exact: true }).click())
  assert.equal(saved.status, 200, JSON.stringify(saved.body))
  assert.equal(saved.sent.notes, 'Ring at the back door')
  assert.equal(saved.sent.reference, 'PO-7781')
  const reread = await api(page, 'GET', `/resources/orders/records/${id}`)
  assert.equal(reread.body.data.notes, 'Ring at the back door')
  assert.equal(reread.body.data.reference, 'PO-7781')
  for (const name of ['note-field.js', 'consumer-field.js']) assertServed(ben, name, legacySha(name), `${name} (previous consumer)`, since)
  await checkScripts(page, ['note-field', 'consumer-field'])
  await assertNoViolations(page, 'the legacy fields')
  step(`legacy: note-field (focused through delegatesFocus) and consumer-field saved what Ben typed (frozen previous consumers, ${COMPAT.find((entry) => entry.id === 'note-field').ref.slice(0, 8)})`)
}

/** Run 4 (current): a failing, throwing or late module gives way to backroom's own UI. */
async function runRecovery(browser) {
  const app = await boot('current')
  try {
    const ben = await person(browser, app, 'ben')
    const page = ben.page
    const id = await orderId(page, 'OP-1001')
    // The composer's module answers 500 after a moment; a draft typed meanwhile stays.
    let release
    const held = new Promise((resolve) => { release = resolve })
    await page.route('**/ops/composer.js*', async (route) => {
      await held
      await route.fulfill({ status: 500, body: 'down' })
    })
    await page.goto(`/admin/resources/orders/records/${id}/edit`)
    const customer = page.locator('input[name=customer]')
    await customer.fill('Draft customer')
    const started = Date.now()
    release()
    await waitBody(page, 'screen:edit', 'native', DEADLINE_MS).catch(async (error) => {
      throw new Error(`${error.message}; the body went ${(await bodyLog(page, 'screen:edit')).join(' → ')}`)
    })
    assert.ok(Date.now() - started <= DEADLINE_MS, 'native within the deadline')
    assert.equal(await customer.inputValue(), 'Draft customer', 'the draft is kept')
    await page.locator('input[name=quantity]').waitFor()
    step('recovery: the composer answered 500 → native within the deadline, native fields, the typed draft kept')
    await page.unroute('**/ops/composer.js*')

    // A board that throws on render: the table, with the same rows and no second list read.
    const dina = await person(browser, app, 'dina')
    await dina.page.route('**/ops/board.js*', (route) =>
      route.fulfill({ contentType: 'text/javascript', body: "import * as kit from '/vendor/backroom/kit/v1/kit.js'\nkit.defineScreen('ops-board', { mode: 'index', render() { window.__brokenBoardRenders = (window.__brokenBoardRenders ?? 0) + 1; throw new Error('a broken board') } })\n" }),
    )
    let reads = 0
    dina.page.on('request', (request) => request.method() === 'GET' && /\/admin\/api\/v2\/resources\/orders$/.test(new URL(request.url()).pathname) && reads++)
    await dina.page.goto('/admin/resources/orders')
    await waitBody(dina.page, 'screen:index', 'native')
    await dina.page.locator('table tbody tr').nth(14).waitFor()
    assert.equal(await dina.page.locator('table tbody tr').count(), 15)
    assert.equal(reads, 1, 'no second list request')
    // The table must come from the render's throw, not from a module that never loaded or defined
    // its tag (a syntax or import error gives the same table).
    const renders = await dina.page.evaluate(() => window.__brokenBoardRenders ?? 0)
    assert.ok(renders > 0, 'the broken board was defined and its render ran (and threw)')
    step(`recovery: a board that throws on render (entered ${renders}×) → the table, the same 15 rows, one list request`)

    // A composer later than the deadline: native at the deadline, and the late module never replaces it.
    const late = await person(browser, app, 'ben')
    await late.page.route('**/ops/composer.js*', async (route) => {
      await new Promise((resolve) => setTimeout(resolve, DEADLINE_MS + 1000))
      await route.continue()
    })
    await late.page.goto('/admin/resources/orders/new')
    await waitBody(late.page, 'screen:create', 'native', DEADLINE_MS + 1000)
    await late.page.waitForResponse((response) => response.url().includes('/ops/composer.js'))
    await late.page.waitForFunction(() => Boolean(customElements.get('ops-compose')))
    const log = await bodyLog(late.page, 'screen:create')
    assert.equal(log.at(-1), 'native', `the late module never replaces the native body: ${log.join(' → ')}`)
    assert.equal(await late.page.locator('ops-compose').count(), 0)
    step(`recovery: the composer ${DEADLINE_MS + 1000} ms late → native at the deadline; once it arrives, still native`)
    await closeAll({ ben, dina, late })
  } finally {
    app.stop()
  }
}

/**
 * Run 5 (current): the board's module broken two ways. Run 2's board check must fail each time,
 * with the failure that names the break; passing would mean the check can't see one.
 */
async function runControl(browser) {
  const app = await boot('current')
  try {
    const source = readFileSync(join(SHOWCASE, 'extensions/ops/board.js'), 'utf8')
    const cases = [
      { name: 'the tag misspelled', body: source.replace("defineScreen('ops-board'", "defineScreen('ops-bored'"), defined: false, failure: /fell back to native/ },
      { name: 'ready never called', body: source.replace("mode: 'index',", "mode: 'index',\n    ready: 'manual',"), defined: true, failure: /never became custom|fell back to native/ },
    ]
    for (const broken of cases) {
      assert.notEqual(broken.body, source, `${broken.name}: the mutation applies`)
      const dina = await person(browser, app, 'dina')
      await dina.page.route('**/ops/board.js*', (route) => route.fulfill({ contentType: 'text/javascript', body: broken.body }))
      await dina.page.goto('/admin/resources/orders')
      let failure = null
      try {
        await assertStayedCustom(dina.page, 'screen:index')
      } catch (error) {
        failure = String(error.message)
      }
      assert.ok(failure, `${broken.name}: the board check passed, so it can't see a broken binding`)
      assert.match(failure, broken.failure, `${broken.name}: the specific failure`)
      const defined = await dina.page.evaluate(() => Boolean(customElements.get('ops-board')))
      assert.equal(defined, broken.defined, `${broken.name}: customElements.get('ops-board')`)
      if (broken.defined) {
        // Defined but never ready: pending from its mount, then native at the deadline.
        const timeline = (await dina.page.evaluate(() => window.__bodies)).filter(([key]) => key === 'screen:index')
        const history = timeline.map(([, value]) => value).filter((value, index, list) => value !== list[index - 1])
        assert.deepEqual(history, ['pending', 'native'], `${broken.name}: the board went ${history.join(' → ')}`)
        const waited = timeline.find(([, value]) => value === 'native')[2] - timeline.find(([, value]) => value === 'pending')[2]
        assert.ok(waited >= DEADLINE_MS - 100 && waited <= DEADLINE_MS + 750, `${broken.name}: native ${Math.round(waited)} ms after pending, at the ${DEADLINE_MS} ms deadline`)
        broken.waited = Math.round(waited)
      }
      step(`control: ${broken.name} → the check fails ("${failure.split(':')[0]}"), ops-board ${defined ? `defined, pending → native after ${broken.waited} ms` : 'undefined'}; the byte check is skipped for this mutated file`)
      await dina.context.close()
    }
  } finally {
    app.stop()
  }
}

// ── Main ──────────────────────────────────────────────────────────────────────────────────────

for (const binary of [BIN, CLI]) {
  if (!existsSync(binary)) throw new Error(`${binary} is missing: cargo build -p backroom-order-ops --features compat && cargo build -p backroom-cli`)
}
rmSync(REPORT, { recursive: true, force: true })
mkdirSync(join(REPORT, 'video'), { recursive: true })
const browser = await chromium.launch()
const started = Date.now()
try {
  if (!WALKTHROUGH_ONLY) await run('1 bytes (frozen)', () => runBytes(browser))
  await run('2+3 happy path and CSP (current)', () => runHappy(browser, 'current'))
  if (!WALKTHROUGH_ONLY) {
    await run('2+3 happy path and CSP (frozen)', () => runHappy(browser, 'frozen'))
    await run('4 recovery (current)', () => runRecovery(browser))
    await run('5 negative control (current)', () => runControl(browser))
  }
} finally {
  await browser.close()
}
// The walkthrough: the current run's videos, in the order their sessions opened (Playwright
// names each file at random), each named after its person.
for (const [index, { who, video }] of recordings.entries()) {
  renameSync(await video.path(), join(REPORT, 'video', `walkthrough-${String(index + 1).padStart(2, '0')}-${who}.webm`))
}
const legacy = COMPAT.filter((entry) => entry.label === 'previous consumer')
const fixtures = COMPAT.filter((entry) => entry.label !== 'previous consumer' && entry.kind !== 'stylesheet')
const header = BASELINE
  ? `Baseline: ${BASELINE.tag} (${BASELINE.commit}); candidate ${report.candidate}`
  : `Frozen: ${legacy.length} previous consumers (\`${legacy[0].ref.slice(0, 8)}\`), ${fixtures.length} release-candidate fixtures (\`${fixtures[0].ref.slice(0, 8)}\`); candidate \`${report.candidate}\``
const lines = [`# Order Operations: browser check`, '', header, '', `${Math.round((Date.now() - started) / 1000)} s in all.`, '']
for (const entry of report.runs) {
  lines.push(`## ${entry.ok ? 'PASS' : 'FAIL'} ${entry.name} (${entry.seconds} s)`, '', ...entry.steps.map((text) => `- ${text}`), '')
  if (entry.evidence.length) {
    lines.push('Evidence:', '', ...entry.evidence.map(({ kind, ...data }) => `- ${kind}: \`${JSON.stringify(data)}\``), '')
  }
  if (entry.error) lines.push('```', entry.error, '```', '')
}
writeFileSync(join(REPORT, 'report.md'), `${lines.join('\n')}\n`)
writeFileSync(join(REPORT, 'report.json'), `${JSON.stringify({ ...report, header }, null, 2)}\n`)
rmSync(SCRATCH, { recursive: true, force: true })
const failed = report.runs.filter((entry) => !entry.ok)
console.log(`\n${header}\n${report.runs.length - failed.length}/${report.runs.length} runs passed; report in ${REPORT}report.md`)
process.exit(failed.length ? 1 : 0)
