// The panel's assistant in a real browser, with the demo app and its scripted model
// (`cargo build -p backroom-demo --features ai`): nothing of the drawer loads before it opens, a
// person's prompt becomes one request that waits, the same prompt again adds none, the keyboard
// works, and nothing is wrong for axe or on the console, in the light and the dark theme.
//
//     node assistant.mjs     (DEMO_BIN overrides target/debug/backroom-demo)
import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { signIn, startDemo } from './demo.mjs'

const axe = readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8')
const scratch = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'assistant-'))
const PROMPT = 'Please publish the article in review.'
let app, browser
try {
  const port = await startDemo(scratch, { started: (process) => (app = process) })
  browser = await chromium.launch()
  // The request the first theme makes still waits in the second.
  await story(port, 'light', { asks: true })
  await story(port, 'dark', { asks: false })
  await without(port)
  console.log('assistant: all checks passed')
} finally {
  await browser?.close().catch(() => {})
  app?.kill()
  rmSync(scratch, { recursive: true, force: true })
}

/** A page of `email`, with what it loads and what it complains about. */
async function open(port, email, colorScheme) {
  const context = await browser.newContext({ baseURL: `http://127.0.0.1:${port}`, viewport: { width: 1280, height: 720 }, colorScheme })
  context.setDefaultTimeout(10_000)
  await signIn(context, email)
  const page = await context.newPage()
  const problems = []
  const scripts = []
  page.on('console', (message) => message.type() === 'error' && problems.push(message.text()))
  page.on('pageerror', (error) => problems.push(String(error)))
  page.on('request', (request) => request.url().includes('AssistantDrawer') && scripts.push(request.url()))
  await page.goto('/admin/approvals')
  await page.locator('h1').first().waitFor()
  return { context, page, problems, scripts }
}

async function scan(page, where, rules = {}) {
  if (!(await page.evaluate(() => Boolean(window.axe)))) await page.evaluate(axe)
  // Colours are read once the sheet has slid in.
  await page.evaluate(() => Promise.all(document.getAnimations().filter((one) => one.effect?.getTiming().iterations !== Infinity).map((one) => one.finished.catch(() => {}))))
  const found = await page.evaluate(async (rules) => (await window.axe.run(document, { rules })).violations.map(({ id, nodes }) => `${id}: ${nodes.map((node) => node.target.join(' ')).join(', ')}`), rules)
  assert.deepEqual(found, [], where)
}

async function story(port, theme, { asks }) {
  const { context, page, problems, scripts } = await open(port, 'lena@example.com', theme)
  const button = page.locator('[data-assistant]')
  await button.waitFor()
  await page.waitForLoadState('networkidle')
  assert.deepEqual(scripts, [], 'nothing of the drawer loads before it opens')

  await button.click()
  const sheet = page.getByRole('dialog', { name: 'Shop helper' })
  const message = sheet.getByLabel('Your message')
  await message.waitFor()
  assert.ok(scripts.length > 0)
  await scan(page, `${theme}: the empty drawer`)
  // A welcome too tall for the screen is read from its start.
  await page.setViewportSize({ width: 320, height: 300 })
  await message.press('Escape')
  await button.click()
  await message.waitFor()
  const box = await sheet.locator('[role=log]').evaluate((log) => [log.parentElement.scrollHeight > log.parentElement.clientHeight, log.parentElement.scrollTop])
  assert.deepEqual(box, [true, 0])
  await page.setViewportSize({ width: 1280, height: 720 })

  // What it may do: a menu in the sheet, where Escape closes only the menu.
  const mode = sheet.locator('[data-mode]')
  assert.equal(await mode.getAttribute('data-mode'), 'standard')
  await mode.focus()
  await mode.press('Enter')
  await page.getByRole('menuitemradio', { name: /^Read only/ }).waitFor()
  // An open menu is outside the page's landmarks, like every menu of the panel: its button names it.
  await scan(page, `${theme}: the choice of a mode`, { region: { enabled: false } })
  await page.keyboard.press('Escape')
  await page.getByRole('menu').waitFor({ state: 'hidden' })
  assert.ok(await sheet.isVisible())
  assert.ok(await mode.evaluate((element) => element === document.activeElement))
  await mode.press('Enter')
  await page.getByRole('menuitemradio', { name: /^Full\b/ }).click()
  await sheet.locator('[data-mode=full]').waitFor()

  const ask = async () => {
    await message.fill(PROMPT)
    await message.press('Enter')
    await sheet.getByRole('button', { name: 'New conversation' }).waitFor()
  }
  await ask()
  const requests = sheet.locator('[data-request]')
  if (asks) {
    assert.equal(await sheet.locator('[data-call=done]').count(), 2)
    assert.equal(await sheet.locator('[data-call=waiting]').count(), 1)
    assert.equal(await sheet.locator('[data-call=refused]').count(), 1)
    assert.equal(await requests.count(), 1)
    await ask()
    assert.equal(await requests.count(), 1, 'the second prompt asks for nothing')
  } else {
    assert.equal(await sheet.locator('[data-call]').count(), 0)
  }
  assert.match(await sheet.locator('[data-answer]').last().innerText(), /already/)
  await scan(page, `${theme}: the conversation`)

  // Escape closes it, the button has the focus again, and the conversation is still there.
  await message.press('Escape')
  await sheet.waitFor({ state: 'hidden' })
  assert.ok(await button.evaluate((element) => element === document.activeElement))
  await button.click()
  await sheet.locator('[data-prompt]').first().waitFor()

  if (asks) {
    await requests.getByRole('link').click()
    await page.waitForURL(/\/approvals\//)
    await sheet.waitFor({ state: 'hidden' })
  } else {
    // The welcome is read from its start also where it replaces a conversation read at its end.
    await page.setViewportSize({ width: 320, height: 300 })
    const scrolled = () => sheet.locator('[role=log]').evaluate((log) => log.parentElement.scrollTop)
    await sheet.locator('[role=log]').evaluate((log) => (log.parentElement.scrollTop = log.parentElement.scrollHeight))
    assert.ok((await scrolled()) > 0)
    await sheet.getByRole('button', { name: 'New conversation' }).click()
    await sheet.locator('[data-welcome]').waitFor()
    assert.equal(await scrolled(), 0)
  }
  assert.deepEqual(problems, [])
  await context.close()
  console.log(`ok   ${theme}`)
}

/** Someone without the assistant's roles has no button. */
async function without(port) {
  const { context, page, scripts } = await open(port, 'ops@example.com', 'light')
  await page.waitForLoadState('networkidle')
  assert.equal(await page.locator('[data-assistant]').count(), 0)
  assert.deepEqual(scripts, [])
  await context.close()
  console.log('ok   without')
}
