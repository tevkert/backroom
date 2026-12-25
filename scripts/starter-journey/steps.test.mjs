// The journey's page checks against pages that must fail them, in Chromium, each page served by a
// local server that answers from its fixtures.
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { after, before, test } from 'node:test'
import { chromium } from 'playwright'
import { describe, expectListed, expectLoginPage, expectSignedOut, Failed } from './steps.mjs'

const FORM = '<form method="post" action="/login"><label>Email <input name="email" type="email"></label><label>Password <input name="password" type="password"></label><button type="submit">Sign in</button></form>'
const html = (body) => `<!doctype html><html><head><meta charset="utf-8"></head><body>${body}</body></html>`

let browser
before(async () => {
  browser = await chromium.launch()
})
after(async () => {
  await browser?.close()
})

/** A page whose requests answer from `pages` (`{ '/path': { status, body, location } }`, or a list
 * of those answered in turn, the last one from then on); closing
 * it stops their server. */
async function fixture(pages) {
  const server = createServer((request, response) => {
    let found = pages[new URL(request.url, 'http://x').pathname]
    if (Array.isArray(found)) found = found.length > 1 ? found.shift() : found[0]
    if (!found) return response.writeHead(404).end('none')
    if (found.location) return response.writeHead(302, { location: found.location }).end()
    response.writeHead(found.status ?? 200, { 'content-type': 'text/html; charset=utf-8' }).end(html(found.body))
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const page = await browser.newPage({ baseURL: `http://127.0.0.1:${server.address().port}` })
  page.on('close', () => server.close())
  return page
}

async function rejects(check, needle) {
  await assert.rejects(check, (error) => error instanceof Failed && error.message.includes(needle), `expected a failure naming "${needle}"`)
}

test('the sign-in page: a redirect to a working form passes', async () => {
  const page = await fixture({ '/admin': { location: '/login' }, '/login': { body: FORM } })
  await expectLoginPage(page, await page.goto('/admin'), 'at /admin')
  await page.close()
})

test('the sign-in page: a /login that answers 500 fails, even with the form drawn', async () => {
  const page = await fixture({ '/admin': { location: '/login' }, '/login': { status: 500, body: FORM } })
  await rejects(expectLoginPage(page, await page.goto('/admin'), 'after signing out, at /admin'), '/login answered 500')
  await page.close()
})

test('the sign-in page: a /login with no form fails', async () => {
  const page = await fixture({ '/admin': { location: '/login' }, '/login': { body: '<p>Welcome</p>' } })
  await rejects(expectLoginPage(page, await page.goto('/admin'), 'at /admin'), 'shows no sign-in form')
  await page.close()
})

test('the sign-in page: a guest left at /admin fails', async () => {
  const page = await fixture({ '/admin': { status: 401, body: 'Unauthenticated' } })
  await rejects(expectLoginPage(page, await page.goto('/admin'), "at a guest's /admin"), 'ended at /admin (401)')
  await page.close()
})

const TITLE = 'Written by the first admin'
const row = (id, title) => `<tr data-backroom-scope="row:${id}"><td>${title}</td><td>Draft</td></tr>`
const list = (rows, aside = '') => `<nav>${aside}</nav><table><tbody>${rows}</tbody></table>`

test("the list: the record's row with its exact title passes", async () => {
  const page = await fixture({ '/list': { body: list(row(7, TITLE)) } })
  await page.goto('/list')
  await expectListed(page, 7, TITLE, { timeout: 500 })
  await page.close()
})

test('the list: the title only in the sidebar fails', async () => {
  const page = await fixture({ '/list': { body: list('', `<a>${TITLE}</a>`) } })
  await page.goto('/list')
  await rejects(expectListed(page, 7, TITLE, { timeout: 500 }), 'no row for record 7')
  await page.close()
})

test("the list: the title in another record's row fails", async () => {
  const page = await fixture({ '/list': { body: list(row(7, 'Something else') + row(8, TITLE)) } })
  await page.goto('/list')
  await rejects(expectListed(page, 7, TITLE, { timeout: 500 }), "record 7's row doesn't read")
  await page.close()
})

test('the list: a cell that only contains the title fails', async () => {
  const page = await fixture({ '/list': { body: list(row(7, `${TITLE} (copy)`)) } })
  await page.goto('/list')
  await rejects(expectListed(page, 7, TITLE, { timeout: 500 }), "record 7's row doesn't read")
  await page.close()
})

test('the list: a hidden cell with the title fails, while another cell keeps the row visible', async () => {
  const hidden = `<tr data-backroom-scope="row:7"><td style="display:none">${TITLE}</td><td>Draft</td></tr>`
  const page = await fixture({ '/list': { body: list(hidden) } })
  await page.goto('/list')
  await rejects(expectListed(page, 7, TITLE, { timeout: 500 }), "record 7's row doesn't read")
  await page.close()
})

// The panel signs out and loads `/admin`, which sends the guest to `/login`.
const SIGNED_IN = { body: `<button onclick="location.href='/admin'">Sign out</button>` }
const signOut = (page) => () => page.getByRole('button', { name: 'Sign out' }).click()

test('signing out: landing on a working /login passes', async () => {
  const page = await fixture({ '/app': SIGNED_IN, '/admin': { location: '/login' }, '/login': { body: FORM } })
  await page.goto('/app')
  await expectSignedOut(page, signOut(page), 'after signing out')
  await page.close()
})

test('signing out: a landing /login that answers 500 fails, though the next visit works', async () => {
  const page = await fixture({ '/app': SIGNED_IN, '/admin': { location: '/login' }, '/login': [{ status: 500, body: FORM }, { body: FORM }] })
  await page.goto('/app')
  await rejects(expectSignedOut(page, signOut(page), 'after signing out'), '/login answered 500')
  // The visit after it works: only the landing's own answer catches the failure.
  await expectLoginPage(page, await page.goto('/admin'), 'at /admin')
  await page.close()
})

test("diagnostics: a failed fill of the password doesn't print it", async () => {
  const secret = 'Sentinel-Password-0123456789'
  // A field Playwright finds but can't fill: its error's call log quotes the value.
  const page = await fixture({ '/login': { body: '<label>Password <input type="password" disabled></label>' } })
  await page.goto('/login')
  const error = await page
    .getByLabel('Password')
    .fill(secret, { timeout: 300 })
    .then(
      () => null,
      (error) => error,
    )
  assert.ok(error?.message.includes(secret), 'the fixture: Playwright quotes the password it failed to fill')
  const text = await describe(error, page, secret)
  assert.ok(!text.includes(secret) && text.includes('[password]'), text)
  // A failure of the journey's own also goes through it.
  assert.ok(!(await describe(new Failed(`signing in with ${secret} failed`), page, secret)).includes(secret))
  await page.close()
})
