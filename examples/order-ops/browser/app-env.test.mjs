// The browser check's app never reaches a database the caller's environment names: the
// environment builder drops every database setting, and a real reset with them exported leaves a
// sentinel database byte for byte as it was. Needs the built app (`cargo build -p
// backroom-order-ops --features compat`), as `check.mjs` does.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import { appEnv, assertIsolated, databaseUrl, reset } from './app-env.mjs'

const REPO = fileURLToPath(new URL('../../../', import.meta.url))
const BIN = process.env.ORDER_OPS_BIN ?? join(REPO, 'target/debug/order-ops')
const SETTINGS = (dir) => ({
  APP_KEY: `base64:${randomBytes(32).toString('base64')}`,
  APP_ENV: 'local',
  DATABASE_URL: databaseUrl(dir),
  SESSION_DRIVER: 'cookie',
  CACHE_STORE: 'memory',
  QUEUE_CONNECTION: 'sync',
})
/** Every database setting `laravel` reads, pointed at `file`. */
const hostile = (file) => ({
  DATABASE_URL: `sqlite://${file}?mode=rwc`,
  DB_WRITE_URL: `sqlite://${file}?mode=rwc`,
  DB_READ_HOSTS: 'replica-1:5432',
  DB_STICKY: 'true',
  DB_MAX_CONNECTIONS: '1',
  DB_TIME_PRECISION: '6',
  DB_CONNECTION: 'sqlite',
  DB_DATABASE: file,
})
const sha = (file) => createHash('sha256').update(readFileSync(file)).digest('hex')

test('the environment builder keeps what a process needs and drops every database setting', () => {
  const dir = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'order-ops-env-'))
  try {
    const parent = { PATH: '/bin', HOME: '/home/x', LANG: 'C.UTF-8', LC_ALL: 'C', NODE_OPTIONS: '--inspect', APP_KEY: 'theirs', ...hostile('/elsewhere/theirs.sqlite') }
    const env = appEnv(parent, SETTINGS(dir))
    assert.deepEqual(Object.keys(env).filter((name) => name.startsWith('DB_')), [])
    assert.equal(env.DATABASE_URL, databaseUrl(dir))
    assert.notEqual(env.APP_KEY, 'theirs')
    assert.equal(env.NODE_OPTIONS, undefined)
    assert.deepEqual([env.PATH, env.HOME, env.LANG, env.LC_ALL], ['/bin', '/home/x', 'C.UTF-8', 'C'])
    assert.doesNotThrow(() => assertIsolated(env, dir))
    assert.throws(() => assertIsolated({ ...env, DB_WRITE_URL: 'sqlite:///x' }, dir), /DB_WRITE_URL/)
    assert.throws(() => assertIsolated({ ...env, DATABASE_URL: `sqlite://${dir}/../escaped.sqlite` }, dir), /lies outside/)
    assert.throws(() => assertIsolated({ ...env, DATABASE_URL: 'postgres://x/y' }, dir), /isn't a SQLite file/)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('a reset with every database setting exported leaves the sentinel as it was', () => {
  assert.ok(existsSync(BIN), `${BIN} is missing: cargo build -p backroom-order-ops --features compat`)
  const scratch = mkdtempSync(join(process.env.BACKROOM_SCRATCH ?? tmpdir(), 'order-ops-env-'))
  try {
    // The sentinel is a real database of the app's, so a reset that reached it would change it.
    const sentinelDir = join(scratch, 'sentinel')
    const appDir = join(scratch, 'app')
    for (const dir of [sentinelDir, appDir]) execFileSync('mkdir', ['-p', dir])
    const sentinel = join(sentinelDir, 'order-ops.sqlite')
    execFileSync(BIN, ['migrate', '--force'], { cwd: sentinelDir, env: { PATH: process.env.PATH, ...SETTINGS(sentinelDir) }, stdio: 'ignore' })
    const before = sha(sentinel)

    // The settings that name a database the app writes (a read replica on SQLite only fails).
    const writes = { DATABASE_URL: `sqlite://${sentinel}?mode=rwc`, DB_WRITE_URL: `sqlite://${sentinel}?mode=rwc` }
    const env = appEnv({ ...process.env, ...writes }, SETTINGS(appDir))
    reset(BIN, appDir, env)
    assert.equal(sha(sentinel), before, 'the sentinel database is unchanged')
    assert.ok(existsSync(join(appDir, 'order-ops.sqlite')), 'the reset made its own database')
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})
