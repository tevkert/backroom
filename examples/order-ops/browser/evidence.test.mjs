// The check's observer in Chromium, on a page of its own: a form's screen that backroom's own
// controls replace stays `native` even when the path changes in the same moment, and only a
// screen whose form left with it is `gone`, which passes only at the record the save opened.
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { chromium } from 'playwright'
import { EVIDENCE, describeHistory, documentHistories, notCustomThroughout } from './evidence.mjs'

const ORIGIN = 'http://observer.test'
const SAVED = '/admin/resources/orders/records/9'
const PAGE = `<!doctype html><body><form id="form"><div id="screen" data-screen="create" data-body="pending"></div></form></body>`

let browser
before(async () => {
  browser = await chromium.launch()
})
after(async () => {
  await browser?.close()
})

/** The page's screen made custom, then `change` run in one task; the session's entries after it. */
async function observe(change) {
  const context = await browser.newContext()
  const entries = []
  await context.exposeBinding('__body', (_source, entry) => {
    entries.push(entry)
  })
  await context.addInitScript(EVIDENCE)
  await context.route(`${ORIGIN}/**`, (route) => route.fulfill({ contentType: 'text/html', body: PAGE }))
  const page = await context.newPage()
  await page.goto(`${ORIGIN}/admin/resources/orders/new`)
  await page.evaluate(() => document.getElementById('screen').setAttribute('data-body', 'custom'))
  await page.waitForFunction(() => window.__bodies.some(([, value]) => value === 'custom'))
  const before = entries.length
  const count = await page.evaluate(() => window.__bodies.length)
  await page.evaluate(change)
  await page.waitForFunction((count) => window.__bodies.length > count, count)
  // The binding's call reaches the session after the page's own record.
  for (let tries = 0; entries.length <= before && tries < 100; tries++) await new Promise((resolve) => setTimeout(resolve, 10))
  await context.close()
  return documentHistories(entries, 'screen:create')
}

test('native controls in place of the screen, with the path changed in the same task, are native', async () => {
  const histories = await observe(() => {
    const form = document.getElementById('form')
    document.getElementById('screen').remove()
    const input = document.createElement('input')
    input.name = 'product_id'
    form.append(input)
    history.pushState({}, '', '/admin/resources/orders/records/9')
  })
  assert.deepEqual(histories.map(describeHistory), ['pending → custom → native'])
  assert.match(notCustomThroughout(histories, SAVED), /went pending → custom → native/)
})

test('a screen that leaves with its form is gone, and passes only at the saved record', async () => {
  const histories = await observe(() => {
    document.getElementById('form').remove()
    history.pushState({}, '', '/admin/resources/orders/records/9')
  })
  assert.deepEqual(histories.map(describeHistory), [`pending → custom → gone (${SAVED})`])
  assert.equal(notCustomThroughout(histories, SAVED), null)
  assert.match(notCustomThroughout(histories, '/admin/resources/orders/records/10'), /not at the saved record/)
  assert.match(notCustomThroughout(histories, undefined), /no save to open a record/)
})

test('a screen that leaves with its form while the page stays put fails the check', async () => {
  const histories = await observe(() => {
    document.getElementById('form').remove()
  })
  assert.deepEqual(histories.map(describeHistory), ['pending → custom → gone (/admin/resources/orders/new)'])
  assert.match(notCustomThroughout(histories, SAVED), /dismissed it at \/admin\/resources\/orders\/new/)
})
