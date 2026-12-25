// Production native screens on their own seeded server. Every browser context
// collects failures from before login until it closes, across full navigations.
import assert from 'node:assert/strict'
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { boot, person, api, watchCsp, REPORT, SCRATCH, POLICY } from './harness.mjs'

const source = readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8')
const diagnostic = 'Failed to load resource: the server responded with a status of 422 (Unprocessable Entity)'
const report = { pages: [], passed: false }

// Exceptions must identify a rule, an exact selector, a reason and an owner.
const exceptions = []
async function scan(page) {
  // A toast or dialog halfway through fading in gives a transient contrast ratio.
  await page.evaluate(async () => {
    const animations = document.getAnimations().filter((a) => Number.isFinite(a.effect?.getTiming().iterations))
    await Promise.allSettled(animations.map((a) => a.finished))
  })
  if (!await page.evaluate(() => Boolean(window.axe))) await page.evaluate(source)
  const findings = await page.evaluate(async () => {
    const { violations } = await window.axe.run(document, {
      runOnly: { type: 'tag', values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa'] },
      resultTypes: ['violations'],
    })
    return violations.flatMap(({ id, nodes }) => nodes
      .filter(({ impact }) => impact === 'critical' || impact === 'serious')
      .map(({ target, failureSummary }) => ({ id, selector: target.join(' > '), failureSummary })))
  })
  return findings.filter((v) => !exceptions.some((e) => e.id === v.id && e.selector === v.selector && e.reason && e.owner))
}

function collectors() {
  const consoleErrors = [], pageErrors = [], violations = []
  let expected = null
  return {
    violations, consoleErrors, pageErrors,
    listen(page) {
      page.on('console', (message) => {
        if (message.type() !== 'error') return
        const url = message.location().url
        const text = message.text()
        if (expected && url === expected && text === diagnostic) {
          expected = null
          return
        }
        consoleErrors.push({ url, text })
      })
      page.on('pageerror', (error) => pageErrors.push(error.message))
    },
    async duplicate(url, submit) {
      expected = url
      try {
        await submit()
      } finally {
        expected = null
      }
    },
    async check(page, name, theme) {
      console.log(theme, name)
      assert.equal(await page.locator('html').evaluate((el) => el.classList.contains('dark')), theme === 'dark')
      const axe = await scan(page)
      const entry = { theme, name, violations: violations.splice(0), consoleErrors: consoleErrors.splice(0), pageErrors: pageErrors.splice(0), axe }
      report.pages.push(entry)
      for (const kind of ['violations', 'consoleErrors', 'pageErrors', 'axe']) assert.deepEqual(entry[kind], [], name + ' ' + kind)
    },
    finish() {
      assert.deepEqual({ violations, consoleErrors, pageErrors }, { violations: [], consoleErrors: [], pageErrors: [] })
    },
  }
}

async function selfTest(browser) {
  const log = collectors()
  const page = await browser.newPage()
  log.listen(page)
  const base = 'http://native.test'
  await watchCsp(page.context(), 'control', log.violations)
  await page.route(base + '/**', (route) => route.request().url() === base + '/'
    ? route.fulfill({ contentType: 'text/html', headers: { 'Content-Security-Policy': POLICY('abc123') },
      body: '<!doctype html><html lang="en"><title>Control</title><body><img src="data:image/gif;base64,R0lGODlhAQABAAD/ACwAAAAAAQABAAACADs="><script nonce="abc123">console.error("collector control");throw Error("uncaught control")</script><script>void 0</script></body></html>' })
    : route.fulfill({ status: 422, body: '{}' }))
  try {
    await page.goto(base)
    assert.ok((await scan(page)).some((v) => v.id === 'image-alt'))
    assert.ok(log.consoleErrors.some((e) => e.text === 'collector control'))
    assert.ok(log.pageErrors.includes('uncaught control'))
    assert.ok(log.violations.some((v) => v.blocked === 'inline'))
    const fail = (path) => page.evaluate(async (path) => (await fetch(path)).text(), path)
    log.consoleErrors.length = 0
    await log.duplicate(base + '/save', async () => {
      await fail('/other')
      await fail('/save')
    })
    await fail('/save')
    assert.deepEqual(log.consoleErrors, ['/other', '/save'].map((path) => ({ url: base + path, text: diagnostic })))
    console.log('Collector controls passed')
  } finally {
    await page.close()
  }
}

async function run() {
  const browser = await chromium.launch()
  let app
  try {
    await selfTest(browser)
    if (process.argv.includes('--self-test')) return
    app = await boot('current', { native: true })
    for (const theme of ['dark', 'light']) await workflow(browser, app, theme)
    await integers(browser, app)
    report.passed = true
  } catch (error) {
    report.failure = error.message
    throw error
  } finally {
    await browser.close()
    app?.stop()
    rmSync(SCRATCH, { recursive: true, force: true })
    if (!process.argv.includes('--self-test')) {
      mkdirSync(REPORT, { recursive: true })
      writeFileSync(join(REPORT, 'native.json'), JSON.stringify(report, null, 2) + '\n')
      const md = ['# Native screens', '', report.passed ? 'Passed' : 'Failed', '',
        '| Theme | Page | CSP | Console | Uncaught | Axe |', '| --- | --- | ---: | ---: | ---: | ---: |',
        ...report.pages.map((p) => [p.theme, p.name, p.violations.length, p.consoleErrors.length, p.pageErrors.length, p.axe.length].join(' | ')),
        '', report.failure ?? '']
      writeFileSync(join(REPORT, 'native.md'), md.join('\n'))
    }
  }
}


const button = (scope, name) => scope.getByRole('button', { name, exact: true })
const main = (page) => page.getByRole('main')
const input = (page, field) => page.locator('[data-field="' + field + '"] input').first()
const focused = (locator) => locator.evaluate((el) => document.activeElement === el)
async function enter(locator) {
  await locator.and(locator.page().locator(':not(:disabled)')).waitFor()
  await locator.focus()
  assert.ok(await focused(locator), 'keyboard focus reached ' + locator)
  await locator.press('Enter')
}
async function request(page, method, end, act, status) {
  const [reply] = await Promise.all([
    page.waitForResponse((response) => {
      const path = new URL(response.url()).pathname
      return response.request().method() === method && path.startsWith('/admin/api/v2/') && path.endsWith(end)
    }),
    act(),
  ])
  if (status) assert.equal(reply.status(), status, await reply.text())
  else assert.ok(reply.ok(), await reply.text())
  return reply
}

async function session(browser, app, who, theme, work, runtime) {
  const log = collectors()
  const { page, context } = await person(browser, app, who, {
    violations: log.violations,
    async prepare(page) {
      page.setDefaultTimeout(7500)
      log.listen(page)
      await page.addInitScript((theme) => localStorage.setItem('backroom:theme', theme), theme)
      if (runtime) await page.addInitScript(setRuntime, runtime)
    },
  })
  try {
    await work(page, (name) => log.check(page, name, theme), log)
  } finally {
    await context.close()
    log.finish()
  }
}

async function compact(page, root, text, last) {
  const search = root.getByRole('searchbox')
  await search.fill(text)
  await search.press('Enter')
  await root.getByRole('link', { name: last, exact: true }).waitFor()
  await search.fill('')
  await search.press('Enter')
  const next = button(root, 'Next page')
  await next.waitFor()
  const sort = button(root, 'Sort by Name')
  await enter(sort)
  await root.locator('th[aria-sort]:not([aria-sort="none"])').waitFor()
  await enter(next)
  await button(root, 'Previous page').and(root.locator(':enabled')).waitFor()
  await enter(button(root, 'Previous page'))
  await button(root, 'Previous page').and(root.locator(':disabled')).waitFor()
}

async function suppliers(page, check) {
  await page.goto('/admin/resources/suppliers')
  const list = main(page)
  const menu = list.getByRole('button', { name: 'Open row menu' }).first()
  await enter(menu)
  await page.getByRole('menu').waitFor()
  assert.equal(await page.getByText('Mark reviewed', { exact: true }).count(), 0)
  await page.keyboard.press('Escape')
  const quick = button(list, 'Flagged')
  await enter(quick)
  await enter(button(page, 'Yes'))
  await page.waitForURL(/flagged/)
  await list.getByRole('link', { name: 'Supplier 01' }).waitFor({ state: 'hidden' })
  await page.goto('/admin/resources/suppliers')
  await enter(button(list, 'Add filter'))
  await page.getByRole('menu').waitFor()
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Escape')
  await page.getByRole('menu').waitFor({ state: 'hidden' })
  const search = list.getByRole('textbox', { name: 'Search' })
  await search.fill('Supplier 22')
  await list.getByRole('link', { name: 'Supplier 22' }).waitFor()
  await search.fill('')
  await list.getByRole('link', { name: 'Supplier 01' }).waitFor()
  const toggle = async (name) => {
    await enter(button(list, 'Columns'))
    await page.getByRole('checkbox', { name, exact: true }).press('Space')
    await page.keyboard.press('Escape')
  }
  await toggle('Flagged')
  const view = list.getByRole('tab', { name: /^Flagged/ })
  await enter(view)
  await button(list, 'Sort by Account number').waitFor()
  await list.getByRole('link', { name: 'Supplier 01' }).waitFor({ state: 'hidden' })
  await list.getByRole('link', { name: 'Supplier 02' }).waitFor()
  await enter(menu)
  await page.getByText('Mark reviewed', { exact: true }).waitFor()
  await page.keyboard.press('Escape')
  await toggle('Account number')
  await button(list, 'Sort by Account number').waitFor({ state: 'hidden' })
  await enter(list.getByRole('tab', { name: 'All', exact: true }))
  await button(list, 'Sort by Created at').waitFor()
  await button(list, 'Sort by Flagged').waitFor({ state: 'hidden' })
  await enter(view)
  await button(list, 'Sort by Created at').waitFor({ state: 'hidden' })
  await button(list, 'Sort by Account number').waitFor({ state: 'hidden' })
  await enter(button(list, 'Next page'))
  await list.getByRole('link', { name: 'Supplier 30' }).waitFor()
  await check('Supplier views and filters')
}

async function create(page, check, log, theme) {
  await page.goto('/admin/resources/suppliers/new')
  await input(page, 'name').fill('New supplier ' + theme)
  const account = input(page, 'account_number')
  const panel = page.locator('details').filter({ has: account })
  await enter(panel.locator('summary'))
  await account.fill('1006')
  await enter(panel.locator('summary'))
  const save = button(page, 'Create supplier')
  const path = '/admin/api/v2/resources/suppliers'
  await log.duplicate(new URL(path, page.url()).href, async () => {
    await request(page, 'POST', path, () => enter(save), 422)
    await page.getByText('Another supplier has this account number.').first().waitFor()
  })
  assert.ok(await focused(account))
  await enter(page.locator('[data-error-summary] button'))
  assert.ok(await focused(account))
  await check('Duplicate account')
  await account.fill(theme === 'dark' ? '20001' : '20002')
  await request(page, 'POST', path, () => enter(save))
  await page.waitForURL(/suppliers\/records\/\d+$/)
  await enter(button(main(page), 'Edit'))
  await input(page, 'name').fill('Edited ' + theme)
  await check('Supplier edit')
  await enter(button(page, 'Save changes'))
  await main(page).getByRole('heading', { name: 'Edited ' + theme }).waitFor()
  await check('Supplier details')
}

async function dispatch(page, check, number) {
  await page.goto('/admin/resources/orders')
  await enter(main(page).getByRole('tab', { name: 'Table' }))
  const row = page.getByRole('row').filter({ hasText: number })
  const trigger = button(row, 'Open row menu')
  await trigger.waitFor()
  const show = async () => {
    await enter(trigger)
    await enter(page.getByRole('menuitem', { name: /Dispatch/ }))
    await page.getByRole('dialog').waitFor()
  }
  await check('Orders table')
  await show()
  const dialog = page.getByRole('dialog')
  const submit = button(dialog, 'Request approval')
  await submit.waitFor()
  await check('Dispatch dialog')
  for (const key of ['Tab', 'Shift+Tab']) {
    for (let n = 0; n < 8; n++) {
      await page.keyboard.press(key)
      assert.ok(await dialog.evaluate((el) => el.contains(document.activeElement)), 'dialog traps ' + key)
    }
  }
  await page.keyboard.press('Escape')
  await dialog.waitFor({ state: 'hidden' })
  assert.ok(await focused(trigger), 'row menu trigger regained focus')
  await show()
  const sent = await request(page, 'POST', '/actions/dispatch', () => enter(submit))
  assert.equal((await sent.json()).status, 'pending_approval')
  await dialog.waitFor({ state: 'hidden' })
  await page.getByRole('button', { name: 'View request' }).waitFor()
  await check('Pending dispatch')
}

async function workflow(browser, app, theme) {
  const dark = theme === 'dark'
  const number = dark ? 'OP-2001' : 'OP-2002'
  await session(browser, app, 'ada', theme, async (page, check, log) => {
    const card = page.locator('[data-resource-list=flagged]')
    await compact(page, card, 'Supplier 24', 'Supplier 24')
    await check('Dashboard')
    await page.goto('/admin/resources/users')
    await page.locator('tbody tr').first().waitFor()
    await check('Users')
    await suppliers(page, check)
    await create(page, check, log, theme)
    await page.goto('/admin/resources/suppliers/records/' + (dark ? 6 : 7))
    await enter(page.getByRole('tab', { name: 'Contacts' }))
    await compact(page, main(page), 'Contact 12', 'Contact 12')
    await check('Contacts tab')
    await enter(main(page).getByRole('link', { name: /View all/ }))
    await page.waitForURL(/supplier-contacts.*supplier_id/)
    await page.locator('tbody tr').first().waitFor()
    await check('All related contacts')
  })
  await session(browser, app, 'dina', theme, (page, check) => dispatch(page, check, number))
  await session(browser, app, 'sam', theme, async (page, check) => {
    const orders = await api(page, 'GET', '/resources/orders?filter[number][eq]=' + number)
    const id = orders.body.data[0].id
    const list = await api(page, 'GET', '/approvals?status=pending')
    const pending = list.body.data.find((item) => item.action_name === 'dispatch' && item.target_ids.includes(String(id)))
    assert.ok(pending)
    await page.goto('/admin/approvals/' + pending.id)
    const approve = button(page, 'Approve and run')
    await approve.waitFor()
    await check('Supervisor approval')
    await request(page, 'POST', '/approvals/' + pending.id + '/approve', () => enter(approve), 200)
    assert.equal((await api(page, 'GET', '/resources/orders/records/' + id)).body.data.status, 'dispatched')
  })
}

function setRuntime({ raw, source }) {
  if (!raw) delete JSON.rawJSON
  if (source !== 'native') {
    const parse = JSON.parse
    JSON.parse = (text, revive) => typeof revive !== 'function' ? parse(text) : parse(text, function (k, v) {
      return revive.call(this, k, v, source === 'empty' ? {} : undefined)
    })
  }
}

async function integers(browser, app) {
  const cases = [
    { raw: true, source: 'native' }, { raw: false, source: 'native' },
    { raw: true, source: 'missing' }, { raw: true, source: 'empty' }, { raw: false, source: 'missing' },
  ]
  for (const [i, runtime] of cases.entries()) {
    await session(browser, app, 'ada', 'light', async (page, check) => {
      const probe = await page.evaluate(() => ({
        raw: typeof JSON.rawJSON === 'function',
        source: JSON.parse('9007199254740993', (_k, _v, context) =>
          context === undefined ? 'missing' : context.source === '9007199254740993' ? 'native' : 'empty'),
      }))
      assert.deepEqual(probe, runtime)
      const id = i + 1
      const first = 9007199254740993n + BigInt(i * 4)
      const path = '/resources/suppliers/records/' + id
      const read = async (value) => {
        const response = await request(page, 'GET', path, () => page.goto('/admin' + path))
        assert.ok((await response.text()).includes('"account_number":' + value))
        await enter(button(main(page), 'Edit'))
      }
      const save = async () => {
        const reply = await request(page, 'PATCH', path, () => enter(button(page, 'Save changes')))
        await page.waitForURL('**/admin' + path)
        await main(page).getByRole('heading', { name: 'Account ' + id }).waitFor()
        return reply.request().postData()
      }
      await read(first)
      await input(page, 'name').fill('Account ' + id)
      assert.doesNotMatch(await save(), /account_number/)
      await enter(button(main(page), 'Edit'))
      const account = input(page, 'account_number')
      if (!await account.isVisible()) await enter(page.locator('details').filter({ has: account }).locator('summary'))
      assert.equal(await account.inputValue(), String(first))
      const second = String(first + 2n)
      await account.fill(second)
      assert.equal(await save(), '{"account_number":' + second + '}')
      await page.goto('/admin/resources/suppliers')
      const response = await request(page, 'GET', path, () => page.goto('/admin' + path))
      assert.ok((await response.text()).includes('"account_number":' + second))
      await main(page).getByRole('heading', { name: 'Account ' + id }).waitFor()
      await check('Integer ' + id + ' (' + runtime.source + ', rawJSON ' + runtime.raw + ')')
    }, runtime)
  }
}

await run()
