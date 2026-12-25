// Runs the demo app for a browser script: migrated and seeded in its own directory, on a free port.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { openSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { appEnv, assertIsolated } from './app-env.mjs'

const REPO = fileURLToPath(new URL('../../../', import.meta.url))
const BIN = process.env.DEMO_BIN ?? join(REPO, 'target/debug/backroom-demo')

/**
 * Starts the demo in `scratch`. `appUrl` is the address the browser uses, when that isn't the
 * demo's own. `started` gets the process as soon as there is one, so the caller can stop it when a
 * later step fails. Answers the port once `/login` does.
 */
export async function startDemo(scratch, { appUrl, started }) {
  const env = appEnv(process.env, {
    APP_KEY: `base64:${randomBytes(32).toString('base64')}`,
    APP_ENV: 'local',
    APP_DEBUG: 'false',
    ...(appUrl ? { APP_URL: appUrl } : {}),
    DATABASE_URL: `sqlite://${join(scratch, 'demo.sqlite')}?mode=rwc`,
    SESSION_DRIVER: 'cookie',
    CACHE_STORE: 'memory',
    QUEUE_CONNECTION: 'sync',
    DEMO_LATENCY: 'false',
    SERVER_HOST: '127.0.0.1',
    // Port 0: the demo binds a free port itself and names it in its log, so none is chosen early.
    SERVER_PORT: '0',
  })
  assertIsolated(env, scratch)
  for (const command of [['migrate'], ['db:seed']]) execFileSync(BIN, command, { cwd: scratch, env, stdio: ['ignore', 'pipe', 'pipe'] })
  const logPath = join(scratch, 'serve.log')
  const log = openSync(logPath, 'w')
  const app = spawn(BIN, [], { cwd: scratch, env, stdio: ['ignore', log, log] })
  started(app)
  for (let tries = 0; ; tries++) {
    const bound = /Server running at `?http:\/\/[^\s`]*:(\d+)/.exec(readFileSync(logPath, 'utf8'))
    if (bound && (await fetch(`http://127.0.0.1:${bound[1]}/login`).then((response) => response.ok, () => false))) return Number(bound[1])
    if (tries > 300 || app.exitCode !== null) throw new Error(`the demo didn't start: ${readFileSync(logPath, 'utf8')}`)
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
}

/** Signs `context` in through the app's login form, sent outside the page. */
export async function signIn(context, email) {
  const login = await context.request.get('/login')
  const token = /name="_token" value="([^"]+)"/.exec(await login.text())[1]
  const posted = await context.request.post('/login', { form: { _token: token, email, password: 'password' }, maxRedirects: 0 })
  assert.ok([302, 303].includes(posted.status()), `${email} signs in: ${posted.status()}`)
}
