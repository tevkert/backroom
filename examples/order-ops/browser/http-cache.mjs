// The panel behind an intermediary that adds the current validator to every conditional `/schema`
// and `/banner` read, in Chromium, with the browser's HTTP cache primed with an older reply: an
// admin's, before their role changed. The server then rightly answers `304` to the app's own
// revalidation; the app must read again past the HTTP cache, so the manifest and the banner it
// shows are the server's current ones, not the cached admin copies. Runs the demo app
// (`cargo build -p backroom-demo`), whose banner only admins see.
//
//     node http-cache.mjs     (DEMO_BIN overrides target/debug/backroom-demo)
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { createServer, request as forward } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright'
import { signIn, startDemo } from './demo.mjs'

const API = '/admin/api/v2'
const SUBJECT = 'lena@example.com'
const ADMIN = 'admin@example.com'

const scratch = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'http-cache-'))
let app, proxy, browser
const failures = []
try {
  await run()
} finally {
  // Startup can fail at any step (a missing binary, a seed that fails): clean up whatever began.
  await browser?.close().catch(() => {})
  proxy?.closeAllConnections()
  proxy?.close()
  app?.kill()
  rmSync(scratch, { recursive: true, force: true })
}
if (failures.length) {
  console.log(`http-cache: ${failures.length} of 3 failed`)
  process.exitCode = 1
} else console.log('http-cache: 3 checks passed')

async function run() {
  // ── The demo, behind the intermediary ─────────────────────────────────────────────────────────

  /** Every read of `/schema` and `/banner` the browser sent, as it reached the server, and the status it got back. */
  const seen = []
  let appending = false
  let stripSnippet = false
  let stripped = 0
  let appPort = null
  const watched = (path) => path === `${API}/schema` || path === `${API}/banner`
  const upstream = (req, headers) =>
    new Promise((resolve, reject) => {
      const out = forward({ host: '127.0.0.1', port: appPort, method: req.method, path: req.url, headers }, resolve)
      out.on('error', reject)
      req.pipe(out)
    })
  // The intermediary binds its own port, so no other process can take it between choosing and binding.
  proxy = createServer(async (req, res) => {
    let read = null
    try {
      const path = req.url.split('?')[0]
      const headers = { ...req.headers }
      if (appending && watched(path) && headers['if-none-match']) {
        // The intermediary: it learns the current tag and adds it to the browser's validator.
        const probe = { ...headers }
        delete probe['if-none-match']
        const current = await new Promise((resolve, reject) => {
          const out = forward({ host: '127.0.0.1', port: appPort, method: 'GET', path: req.url, headers: probe }, (reply) => {
            reply.resume()
            resolve(reply.headers.etag)
          })
          out.on('error', reject)
          out.end()
        })
        headers['if-none-match'] = `${headers['if-none-match']}, ${current}`
      }
      if (watched(path)) seen.push((read = { path: path.slice(API.length), inm: headers['if-none-match'] ?? null, status: null }))
      if (stripSnippet) delete headers['accept-encoding']
      const reply = await upstream(req, headers)
      if (read) read.status = reply.statusCode
      if (stripSnippet && String(reply.headers['content-type']).startsWith('text/html')) {
        // A shell without the prefetch snippet, as an embedding server that leaves it out serves it.
        const chunks = []
        for await (const chunk of reply) chunks.push(chunk)
        const html = Buffer.concat(chunks).toString('utf8')
        const without = html.replace(/<script(?:\s[^>]*)?>(?:(?!<\/script>)[\s\S])*__backroomSchemaPrefetch(?:(?!<\/script>)[\s\S])*<\/script>/, '')
        if (without !== html) stripped++
        const replyHeaders = { ...reply.headers }
        delete replyHeaders['content-length']
        delete replyHeaders.etag
        res.writeHead(reply.statusCode, replyHeaders)
        res.end(without)
        return
      }
      res.writeHead(reply.statusCode, reply.headers)
      reply.pipe(res)
    } catch (error) {
      if (read) read.status = 502
      res.writeHead(502)
      res.end(String(error))
    }
  })
  await new Promise((resolve, reject) => {
    proxy.once('error', reject)
    proxy.listen(0, '127.0.0.1', resolve)
  })
  const base = `http://127.0.0.1:${proxy.address().port}`

  appPort = await startDemo(scratch, { appUrl: base, started: (process) => (app = process) })

  // ── Helpers ───────────────────────────────────────────────────────────────────────────────────

  browser = await chromium.launch()

  /** A signed-in browser context. */
  async function signedIn(email, { clock = false } = {}) {
    const context = await browser.newContext({ baseURL: base })
    if (clock) await context.clock.install()
    await signIn(context, email)
    return context
  }

  /** A read or write through the page, as the SPA sends it (cookies, identity); `cache` as given. */
  const api = (page, method, path, { body, cache = 'no-store' } = {}) =>
    page.evaluate(
      async ([method, path, body, cache]) => {
        const boot = JSON.parse(document.getElementById('backroom-bootstrap').textContent)
        const headers = { Accept: 'application/json', ...(boot.identity ? { 'X-Backroom-Identity': boot.identity } : {}), ...(body ? { 'Content-Type': 'application/json' } : {}) }
        const response = await fetch(`${boot.apiBase}${path}`, { method, headers, body: body ? JSON.stringify(body) : undefined, credentials: 'same-origin', cache })
        return { status: response.status, etag: response.headers.get('etag'), body: await response.json().catch(() => null) }
      },
      [method, path, body ?? null, cache],
    )

  const stored = (page) =>
    page.evaluate(() => {
      const boot = JSON.parse(document.getElementById('backroom-bootstrap').textContent)
      return JSON.parse(sessionStorage.getItem(`backroom:${boot.panel}:schema`) ?? 'null')
    })
  const shown = (page) => page.waitForSelector('nav a', { timeout: 30_000 })

  const admin = await signedIn(ADMIN)
  const adminPage = await admin.newPage()
  await adminPage.goto('/admin')
  await shown(adminPage)
  const users = await api(adminPage, 'GET', '/resources/users?per_page=100')
  const subject = users.body.data.find((user) => user.email === SUBJECT)
  assert.ok(subject, `${SUBJECT} is seeded`)
  const setRole = async (role) => {
    const changed = await api(adminPage, 'PATCH', `/resources/users/records/${subject.id}`, { body: { role } })
    assert.equal(changed.status, 200, `the role becomes ${role}: ${JSON.stringify(changed.body)}`)
  }

  /** The subject as an admin, their manifest and banner in Chromium's HTTP cache. */
  async function primed({ withoutSnippet = false } = {}) {
    appending = false
    stripSnippet = withoutSnippet
    await setRole('admin')
    const context = await signedIn(SUBJECT, { clock: true })
    const page = await context.newPage()
    await page.goto('/admin')
    await shown(page)
    assert.deepEqual((await stored(page))?.manifest.actor.roles, ['admin'], 'the tab holds the admin manifest')
    assert.ok(await page.$('[data-banner]'), 'and shows the admin banner')
    // Chromium's HTTP cache holds the admin's replies, as it does after any default-mode read.
    for (const path of ['/schema', '/banner']) {
      const primer = await api(page, 'GET', path, { cache: 'default' })
      assert.equal(primer.status, 200, `${path} primed`)
    }
    await setRole('ops')
    seen.length = 0
    stripped = 0
    appending = true
    return { context, page }
  }

  async function check(name, body) {
    try {
      await body()
      console.log(`ok - ${name}`)
    } catch (error) {
      failures.push(name)
      console.log(`not ok - ${name}\n  ${String(error.message).split('\n').join('\n  ')}`)
    }
  }

  // ── The checks ────────────────────────────────────────────────────────────────────────────────

  async function reloadsTheManifest(withoutSnippet) {
    const { context, page } = await primed({ withoutSnippet })
    try {
      await page.reload()
      await shown(page)
      if (withoutSnippet) {
        assert.ok(stripped > 0, 'the reloaded shell was served without the prefetch snippet')
        assert.ok(!(await page.content()).includes('__backroomSchemaPrefetch'), 'and the page has no snippet')
      }
      await page
        .waitForFunction(() => {
          const boot = JSON.parse(document.getElementById('backroom-bootstrap').textContent)
          return JSON.parse(sessionStorage.getItem(`backroom:${boot.panel}:schema`) ?? 'null')?.manifest.actor.roles[0] === 'ops'
        }, null, { timeout: 15_000 })
        .catch(() => {})
      const reads = seen.filter((read) => read.path === '/schema')
      const conditional = reads.findIndex((read) => read.inm !== null)
      assert.ok(conditional >= 0, `the app revalidated its copy: ${JSON.stringify(reads)}`)
      assert.ok(reads.slice(conditional + 1).some((read) => read.inm === null && read.status === 200), `a later read reached the server without a validator and got 200: ${JSON.stringify(reads)}`)
      assert.deepEqual((await stored(page))?.manifest.actor.roles, ['ops'], 'the tab holds the ops manifest')
    } finally {
      await context.close()
    }
  }

  await check('a reload with the prefetch snippet shows the current manifest, not the cached admin one', () => reloadsTheManifest(false))
  await check('a reload without the prefetch snippet shows the current manifest, not the cached admin one', () => reloadsTheManifest(true))
  await check('a banner revalidated after a minute shows the current banner, not the cached admin one', async () => {
    const { context, page } = await primed()
    try {
      await page.clock.fastForward('01:05')
      await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')))
      await page.waitForFunction(() => document.querySelector('[data-banner]') === null, null, { timeout: 15_000 }).catch(() => {})
      const reads = seen.filter((read) => read.path === '/banner')
      const conditional = reads.findIndex((read) => read.inm !== null)
      assert.ok(conditional >= 0, `the banner revalidated: ${JSON.stringify(reads)}`)
      assert.ok(reads.slice(conditional + 1).some((read) => read.inm === null && read.status === 200), `a later read reached the server without a validator and got 200: ${JSON.stringify(reads)}`)
      assert.ok((await page.$('[data-banner]')) === null, 'the admin banner is gone (ops see none)')
    } finally {
      await context.close()
    }
  })

}
