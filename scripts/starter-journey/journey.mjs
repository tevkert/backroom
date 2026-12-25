// The getting-started starter's first admin in Chromium, from a guest's first visit to signing out.
// `scripts/docs-check` serves the starter it built, creates the admin with the guide's command and
// runs this with the server's address and the admin's credentials:
//
//   JOURNEY_BASE=http://127.0.0.1:8000 JOURNEY_EMAIL=you@example.com JOURNEY_NAME='Your Name' JOURNEY_PASSWORD=… node journey.mjs
//
// Each step prints one line; the first that fails exits 1 with what the page showed.
import { chromium } from 'playwright'
import { describe, expectListed, expectLoginPage, expectSignedOut, fail, path, shown } from './steps.mjs'

const BASE = required('JOURNEY_BASE')
const EMAIL = required('JOURNEY_EMAIL')
const NAME = required('JOURNEY_NAME')
const PASSWORD = required('JOURNEY_PASSWORD')
const TITLE = 'Written by the first admin'
const API = '/admin/api/v2'

function required(name) {
  const value = process.env[name]
  if (!value) {
    console.error(`journey: ${name} is not set`)
    process.exit(2)
  }
  return value
}

const step = (text) => console.log(text)

/** The page's own session API request, with its cookies and identity header. */
async function api(page, method, route) {
  return page.evaluate(
    async ([method, url]) => {
      const node = document.getElementById('backroom-bootstrap')
      const boot = node ? JSON.parse(node.textContent) : {}
      const headers = { accept: 'application/json', ...(boot.identity ? { 'x-backroom-identity': boot.identity } : {}) }
      const response = await fetch(url, { method, headers })
      return { status: response.status, body: await response.json().catch(() => null) }
    },
    [method, API + route],
  )
}

const started = performance.now()
const browser = await chromium.launch()
const context = await browser.newContext({ baseURL: BASE, viewport: { width: 1280, height: 800 } })
const page = await context.newPage()
page.setDefaultTimeout(15_000)
try {
  // 1. A guest who opens the panel is sent to the app's login page.
  await expectLoginPage(page, await page.goto('/admin'), "at a guest's /admin")
  step('a guest who opens /admin lands on /login')

  // 2. The first admin signs in with the password the guide's command printed.
  await page.getByLabel('Email').fill(EMAIL)
  await page.getByLabel('Password').fill(PASSWORD)
  // The page the form's redirect lands on: the panel, or the login page again with the error.
  await Promise.all([
    page.waitForResponse((response) => response.request().redirectedFrom()?.method() === 'POST'),
    page.getByRole('button', { name: 'Sign in' }).click(),
  ])
  await page.waitForLoadState('load')
  if (!path(page).startsWith('/admin')) fail(`signing in as ${EMAIL} ended at ${path(page)}, not in the panel; ${await shown(page)}`)
  const schema = await api(page, 'GET', '/schema')
  if (schema.status !== 200) fail(`the signed-in panel's /schema answered ${schema.status}`)
  const roles = schema.body?.actor?.roles ?? []
  if (!roles.includes('admin')) fail(`${EMAIL} signed in with roles [${roles.join(', ')}], not as an admin`)
  await page.getByRole('link', { name: 'Articles', exact: true }).first().waitFor()
  step(`${EMAIL} signs in and sees Articles in the panel`)

  // 3. They create an article through the panel's form.
  await page.goto('/admin/resources/articles/new')
  await page.getByLabel('Title').fill(TITLE)
  await page.getByLabel('Body').fill('Created through the browser by the starter check.')
  await page.getByLabel('Status').selectOption({ label: 'Draft' })
  const [created] = await Promise.all([
    page.waitForResponse((response) => response.request().method() === 'POST' && new URL(response.url()).pathname === `${API}/resources/articles`),
    page.getByRole('button', { name: /^Create\b/ }).click(),
  ])
  if (created.status() !== 201) fail(`creating the article answered ${created.status()}: ${await created.text()}`)
  const id = (await created.json()).data?.id
  step(`they create article ${id} through the form`)

  // 4. A full reload of the list still shows it: it was saved, not only drawn.
  await page.goto('/admin/resources/articles')
  await page.reload({ waitUntil: 'load' })
  await expectListed(page, id, TITLE)
  step(`the articles list shows it in record ${id}'s row after a full reload`)

  // 5. They sign out from the account menu, under their name at the bottom of the sidebar.
  await page.getByRole('button', { name: NAME }).first().click()
  await expectSignedOut(page, () => page.getByRole('menuitem', { name: 'Sign out' }).click(), 'after signing out')
  step('they sign out from the account menu and land on a working /login')

  // 6. Their session no longer opens the panel or its API.
  await expectLoginPage(page, await page.goto('/admin'), 'after signing out, at /admin')
  const after = await context.request.get(`${API}/schema`, { headers: { accept: 'application/json' } })
  if (after.status() !== 401) fail(`after signing out, the panel's /schema answered ${after.status()}, not 401`)
  step('after signing out, /admin sends them to a working /login and the API answers 401')
  step(`the browser journey took ${((performance.now() - started) / 1000).toFixed(1)} s`)
} catch (error) {
  console.error(await describe(error, page, PASSWORD))
  process.exitCode = 1
} finally {
  await browser.close()
}
