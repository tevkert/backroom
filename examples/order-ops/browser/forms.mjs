// The forms' refusals where only a real browser can answer: half-typed numbers (the browser reports
// `badInput` and hands the page an empty value), tabs and panels that hide the control, the Enter
// key, and whether the reason a save failed is on the screen. Runs the demo app
// (`cargo build -p backroom-demo`).
//
//     node forms.mjs     (DEMO_BIN overrides target/debug/backroom-demo)
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { signIn, startDemo } from './demo.mjs'

const API = '/admin/api/v2'
// Not the button beside it that previews the change.
const SAVE = 'form button[type=submit]:not([data-submit])'
const scratch = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'forms-'))
let app, browser
let ran = 0
const failures = []
try {
  await run()
} finally {
  await browser?.close().catch(() => {})
  app?.kill()
  rmSync(scratch, { recursive: true, force: true })
}
if (failures.length) {
  console.log(`forms: ${failures.length} of ${ran} failed`)
  process.exitCode = 1
} else console.log(`forms: ${ran} checks passed`)

async function run() {
  const port = await startDemo(scratch, { started: (process) => (app = process) })
  browser = await chromium.launch()
  const context = await browser.newContext({ baseURL: `http://127.0.0.1:${port}`, viewport: { width: 1280, height: 720 } })
  context.setDefaultTimeout(10_000)
  await signIn(context, 'admin@example.com')

  /** An edit form, the writes it sends, and what `answer` makes the server say to them. */
  async function edit(path, answer) {
    const page = await context.newPage()
    const writes = []
    await page.route(`**${API}/**`, async (route) => {
      const request = route.request()
      if (request.method() !== 'PATCH') return route.continue()
      writes.push(request.postDataJSON())
      return answer ? route.fulfill(answer) : route.continue()
    })
    await page.goto(`/admin/resources/${path}/edit`)
    await page.locator('form [data-field]').first().waitFor()
    const field = (name) => page.locator(`[data-field="${name}"]`)
    return {
      page,
      writes,
      field,
      input: (name) => field(name).locator('input').first(),
      save: () => page.locator(SAVE).click(),
      summary: page.locator('[data-error-summary]'),
      /** Types over what `control` holds, key by key. */
      async type(control, text) {
        await control.click()
        await control.press('ControlOrMeta+a')
        await control.press('Delete')
        await control.pressSequentially(text)
      },
    }
  }

  /** The id of an order that has lines. */
  async function orderWithLines() {
    const page = await context.newPage()
    await page.goto('/admin')
    return page.evaluate(async (base) => {
      const { identity } = JSON.parse(document.getElementById('backroom-bootstrap').textContent)
      const read = (path) => fetch(`${base}${path}`, { headers: { Accept: 'application/json', ...(identity ? { 'X-Backroom-Identity': identity } : {}) } }).then((reply) => reply.json())
      for (const { id } of (await read('/resources/orders')).data) {
        const { data, inline } = await read(`/resources/orders/records/${id}`)
        if (inline?.lines.rows.length && data.status === 'pending') return id
      }
      throw new Error('no order has lines')
    }, API)
  }

  const focused = (control) => control.evaluate((element) => element === document.activeElement)
  const onScreen = (control) =>
    control.evaluate((element) => {
      const box = element.getBoundingClientRect()
      return box.height > 0 && box.top >= 0 && box.bottom <= window.innerHeight && element.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2))
    })

  async function check(name, body) {
    ran++
    try {
      await body()
      console.log(`ok   ${name}`)
    } catch (error) {
      failures.push(name)
      console.log(`FAIL ${name}\n${error.stack}`)
    } finally {
      for (const page of context.pages()) await page.close()
    }
  }

  await check('a half-typed number stops Save, and Enter sends nothing', async () => {
    const form = await edit('products/records/1')
    const weight = form.input('weight_kg')
    await form.type(weight, '1e')
    assert.ok(await weight.evaluate((element) => element.value === '' && element.validity.badInput), 'the browser hides the text from the page')
    await form.save()
    await form.summary.waitFor()
    assert.match(await form.field('weight_kg').innerText(), /Enter a number\./)
    assert.ok(await focused(weight))
    await weight.press('Enter')
    assert.deepEqual(form.writes, [])
    await form.type(weight, '1.5')
    await form.save()
    await form.page.waitForURL((url) => !url.pathname.endsWith('/edit'))
    assert.deepEqual(form.writes, [{ weight_kg: 1.5 }])
  })

  await check('a problem on another tab opens the tab and takes focus', async () => {
    const form = await edit('products/records/1')
    const url = form.input('page_url')
    await form.type(url, 'not a url')
    await form.page.getByRole('tab', { name: 'Attributes' }).click()
    assert.ok(!(await url.isVisible()))
    await form.save()
    await url.waitFor()
    assert.ok(await focused(url))
    assert.ok(await onScreen(url))
    assert.deepEqual(form.writes, [])
  })

  await check('a problem in a closed panel opens the panel and takes focus', async () => {
    const form = await edit('products/records/1')
    const cost = form.input('cost_cents')
    const panel = form.page.locator('summary, button', { hasText: 'Internal' }).first()
    if (!(await cost.isVisible())) await panel.click()
    await form.type(cost, '4.999')
    await panel.click()
    assert.ok(!(await cost.isVisible()))
    await form.save()
    await cost.waitFor()
    assert.ok(await focused(cost))
    assert.deepEqual(form.writes, [])
    await form.type(cost, '4.99')
    await form.save()
    await form.page.waitForURL((url) => !url.pathname.endsWith('/edit'))
    assert.deepEqual(form.writes, [{ cost_cents: 499 }])
  })

  await check('a row\'s number is refused by its place, and saves once it reads', async () => {
    const form = await edit(`orders/records/${await orderWithLines()}`)
    const row = form.field('lines').locator('fieldset').first()
    const quantity = row.locator('[data-path="quantity"] input')
    const price = row.locator('[data-path="unit_price_cents"] input')
    await form.type(quantity, '1.5')
    await form.type(price, '12.')
    await form.save()
    await form.summary.waitFor()
    assert.match(await form.summary.innerText(), /Lines › #1 › Quantity.*Enter a whole number\./s)
    assert.ok(await focused(quantity))
    assert.deepEqual(form.writes, [])
    await form.type(quantity, '7')
    await form.type(price, '12.05')
    await form.save()
    await form.page.waitForURL((url) => !url.pathname.endsWith('/edit'))
    const [line] = form.writes[0].lines.rows
    assert.deepEqual([line.quantity, line.unit_price_cents], [7, 1205])
  })

  await check('a save the server refuses shows why where Save was pressed', async () => {
    const body = { error: { code: 'internal_error', message: 'The server is down.', trace_id: 't' } }
    const form = await edit('products/records/1', { status: 500, contentType: 'application/json', body: JSON.stringify(body) })
    await form.type(form.input('name'), 'Another name')
    for (let attempt = 0; attempt < 2; attempt++) {
      await form.page.locator(SAVE).scrollIntoViewIfNeeded()
      await form.save()
      const alert = form.page.getByRole('alert').filter({ hasText: 'The server is down.' })
      await alert.waitFor()
      await form.page.waitForFunction(() => document.activeElement?.getAttribute('role') === 'alert')
      assert.ok(await onScreen(alert), `attempt ${attempt + 1}`)
    }
  })
}
