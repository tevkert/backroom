// Takes the README's two pictures from the freshly seeded demo:
//
//   cargo build -p backroom-demo && (cd examples/order-ops/browser && npm ci && node screenshots.mjs)
//
// after `cd ui && npm run build`. Run it again when what they show changes; it's not a check.
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'
import { signIn, startDemo } from './demo.mjs'

const IMAGES = fileURLToPath(new URL('../../../docs/images/', import.meta.url))
const LIMIT = 400_000
const scratch = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'backroom-screenshots-'))
let app
let browser
try {
  const port = await startDemo(scratch, { started: (child) => { app = child } })
  browser = await chromium.launch()
  const context = await browser.newContext({
    baseURL: `http://127.0.0.1:${port}`, viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2,
    colorScheme: 'light', reducedMotion: 'reduce', locale: 'en-US', timezoneId: 'UTC',
  })
  await signIn(context, 'admin@example.com')
  const page = await context.newPage()
  mkdirSync(IMAGES, { recursive: true })
  const shoot = async (name) => {
    await page.waitForLoadState('networkidle')
    await page.evaluate(() => document.fonts.ready)
    const image = await page.screenshot({ animations: 'disabled', caret: 'hide' })
    assert.ok(image.length < LIMIT, `${name}.png is ${image.length} bytes, over ${LIMIT}`)
    writeFileSync(join(IMAGES, `${name}.png`), image)
    console.log(`${name}.png: ${image.length} bytes`)
  }

  // An agent's request to publish, with its reason and what will change.
  await page.goto('/admin/approvals')
  await page.getByRole('button', { name: 'Dismiss' }).click() // the demo's banner, for good
  const requests = page.getByLabel('Requests', { exact: true })
  await requests.getByRole('button').filter({ hasText: 'moderator-agent' }).filter({ hasText: 'Publish' }).first().click()
  await page.locator('[data-request-reason]').waitFor()
  await shoot('approvals')

  // A list with its metrics, in one person's scope.
  await page.goto('/admin/resources/orders')
  await page.locator('tbody tr').first().waitFor()
  await shoot('orders')
} finally {
  await browser?.close()
  app?.kill()
  rmSync(scratch, { recursive: true, force: true })
}
