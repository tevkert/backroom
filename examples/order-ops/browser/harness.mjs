// A fresh app directory, a free port and a browser context per signed-in person.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { mkdtempSync, openSync, readFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { appEnv, databaseUrl, reset } from './app-env.mjs'
import { EVIDENCE } from './evidence.mjs'

export const SHOWCASE = fileURLToPath(new URL('../', import.meta.url))
export const REPO = join(SHOWCASE, '../..')
export const BIN = process.env.ORDER_OPS_BIN ?? join(REPO, 'target/debug/order-ops')
export const CLI = process.env.BACKROOM_CLI_BIN ?? join(REPO, 'target/debug/backroom')
export const REPORT = fileURLToPath(new URL('report/', import.meta.url))
export const SCRATCH = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'order-ops-browser-'))
const PEOPLE = { ada: 'ada@example.com', ben: 'ben@example.com', sam: 'sam@example.com', dina: 'dina@example.com' }
const ROLES = { ada: 'admin', ben: 'sales', sam: 'supervisor', dina: 'dispatcher' }
/** The policy the app sends with every admin page, with that page's nonce. */
export const POLICY = (nonce) =>
  `default-src 'self'; script-src 'nonce-${nonce}'; style-src 'self' 'nonce-${nonce}'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`

export const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')
// ── The server ────────────────────────────────────────────────────────────────────────────────

const freePort = () =>
  new Promise((resolve, reject) => {
    const server = createServer()
    server.unref()
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      server.close(() => resolve(port))
    })
  })

/** The app in `mode`, reset by its two commands into a fresh directory and served on a free port. */
export async function boot(mode, { native = false } = {}) {
  const dir = mkdtempSync(join(SCRATCH, `${mode}-`))
  const port = await freePort()
  const base = `http://127.0.0.1:${port}`
  // Only the check's own settings and what a process needs to start: never a database the
  // caller's environment names (app-env.mjs).
  const env = appEnv(process.env, {
    APP_KEY: `base64:${randomBytes(32).toString('base64')}`,
    APP_ENV: 'local',
    APP_DEBUG: 'false',
    APP_URL: base,
    DATABASE_URL: databaseUrl(dir),
    SESSION_DRIVER: 'cookie',
    CACHE_STORE: 'memory',
    QUEUE_CONNECTION: 'sync',
    ORDER_OPS_EXTENSIONS: mode,
    ...(native ? { ORDER_OPS_NATIVE: '1' } : {}),
  })
  const command = reset(BIN, dir, env)
  if (native) command('order-ops:native-fixtures')
  const log = openSync(join(dir, 'serve.log'), 'w')
  const child = spawn(BIN, ['serve', '--host', '127.0.0.1', '--port', String(port)], { cwd: dir, env, stdio: ['ignore', log, log] })
  for (let tries = 0; ; tries++) {
    const up = await fetch(`${base}/login`).then((response) => response.ok, () => false)
    if (up) break
    if (tries > 300 || child.exitCode !== null) throw new Error(`the app didn't start: ${readFileSync(join(dir, 'serve.log'), 'utf8')}`)
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
  return { mode, base, dir, env, command, stop: () => child.kill() }
}

// The same listener and document script run on the collector control and the app.
export async function watchCsp(context, who, violations) {
  await context.exposeBinding('__cspViolation', ({ page }, violation) => {
    violations.push({ ...violation, page: new URL(page.url()).pathname, who })
  })
  await context.addInitScript(EVIDENCE)
}

/** A person's browser session: their own context, signed in through the login form. */
export async function person(browser, app, who, { video = false, violations, caption, recordings, prepare }) {
  const context = await browser.newContext({ baseURL: app.base, ...(video ? { recordVideo: { dir: join(REPORT, 'video'), size: { width: 1280, height: 800 } } } : {}), viewport: { width: 1280, height: 800 } })
  await watchCsp(context, who, violations)
  // Every container value of every document the session opens: [key, value, document, path].
  const bodies = []
  await context.exposeBinding('__body', (_source, entry) => {
    bodies.push(entry)
  })
  if (video) await context.addInitScript(caption)
  const page = await context.newPage()
  if (video) recordings.push({ who, video: page.video() })
  const modules = new Map()
  // Every extension response, in order, so each document's loads can be checked on their own.
  const loads = []
  page.on('response', async (response) => {
    const url = new URL(response.url())
    if (!url.pathname.startsWith('/vendor/backroom/ext/')) return
    try {
      const served = { status: response.status(), sha256: sha256(await response.body()) }
      modules.set(url.pathname + url.search, served)
      loads.push({ url: url.pathname + url.search, ...served })
    } catch {
      // A response whose body never arrived (a test's own abort).
    }
  })
  await prepare?.(page)
  await page.goto('/login')
  await page.fill('input[name=email]', PEOPLE[who])
  await page.fill('input[name=password]', 'password')
  await Promise.all([page.waitForURL(/\/admin(\/|$)/), page.locator('form:has(input[name=email][type=email]) button[type=submit]').click()])
  const signedIn = { who, context, page, modules, loads, bodies, recorded: video }
  const manifest = await api(page, 'GET', '/schema')
  assert.deepEqual(manifest.body.actor.roles, [ROLES[who]], `signed in as ${who}`)
  signedIn.actor = manifest.body.actor.id
  return signedIn
}

/** The session API, as the page's own `fetch` sends it (cookies, identity). */
export async function api(page, method, path, body) {
  return page.evaluate(
    async ([method, path, body]) => {
      const boot = JSON.parse(document.getElementById('backroom-bootstrap').textContent)
      const headers = { accept: 'application/json', ...(boot.identity ? { 'x-backroom-identity': boot.identity } : {}), ...(body ? { 'content-type': 'application/json' } : {}) }
      const response = await fetch(`/admin/api/v2${path}`, { method, headers, body: body ? JSON.stringify(body) : undefined })
      return { status: response.status, body: await response.json().catch(() => null) }
    },
    [method, path, body ?? null],
  )
}
