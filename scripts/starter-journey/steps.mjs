// The journey's checks that read a page, apart from the journey so `steps.test.mjs` can hand each
// one a page that must fail it.

export class Failed extends Error {}

export const fail = (message) => {
  throw new Failed(message)
}

export const path = (page) => new URL(page.url()).pathname

/** `text` without `secret`: no diagnostic shows the generated password. */
export const redact = (text, secret) => (secret ? String(text).split(secret).join('[password]') : String(text))

/** What the page showed when a step failed: where it was and the start of its text. */
export async function shown(page) {
  const text = await page
    .locator('body')
    .innerText({ timeout: 2000 })
    .catch(() => '')
  return `at ${page.url()}:\n${text.replace(/\n{2,}/g, '\n').slice(0, 800)}`
}

/**
 * What a failed step prints: its own message, or Playwright's error with what the page showed.
 * Playwright's errors quote the arguments of the call that failed (a `fill` of the password
 * among them), so the password is taken out of both.
 */
export async function describe(error, page, secret) {
  const text = error instanceof Failed ? error.message : `${error.message}\n${await shown(page)}`
  return redact(text, secret)
}

/**
 * The app's sign-in page, reached by `response` (the last of a navigation's redirects): at
 * `/login`, answered successfully, with its email and password fields and its button.
 */
export async function expectLoginPage(page, response, when) {
  if (path(page) !== '/login') fail(`${when}, the page ended at ${path(page)} (${response?.status()}), not at /login`)
  if (!response?.ok()) fail(`${when}, /login answered ${response?.status()}`)
  for (const control of [page.getByLabel('Email'), page.getByLabel('Password'), page.getByRole('button', { name: 'Sign in' })]) {
    if (!(await control.first().isVisible())) fail(`${when}, /login shows no sign-in form; ${await shown(page)}`)
  }
}

/**
 * The list's row for record `id` (the panel marks each row `data-backroom-scope="row:<id>"`) has
 * a cell that reads exactly `title`: the record is listed, not merely named somewhere on the page.
 */
export async function expectListed(page, id, title, { timeout } = {}) {
  const row = page.locator(`tr[data-backroom-scope="row:${id}"]`)
  try {
    await row.waitFor({ timeout })
  } catch {
    fail(`the list has no row for record ${id}; ${await shown(page)}`)
  }
  // Only cells a person sees: a hidden cell's text still reads as its content.
  const cells = await row.first().locator('td').filter({ visible: true }).allInnerTexts()
  if (!cells.some((cell) => cell.trim() === title)) fail(`record ${id}'s row doesn't read "${title}": [${cells.map((cell) => cell.trim()).join(' | ')}]`)
}

/**
 * Runs `act` (the click that ends the session) and checks the page the browser lands on: the
 * navigation's own `/login` answer and its form, not only a later visit's.
 */
export async function expectSignedOut(page, act, when) {
  const [response] = await Promise.all([
    page.waitForResponse((response) => response.request().isNavigationRequest() && response.frame() === page.mainFrame() && new URL(response.url()).pathname === '/login'),
    act(),
  ])
  await page.waitForURL((url) => url.pathname === '/login')
  await page.waitForLoadState('load')
  await expectLoginPage(page, response, when)
}
