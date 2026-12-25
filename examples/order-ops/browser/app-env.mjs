// The environment the browser check runs the app in, and the reset it runs first. The app reads
// its environment ahead of `.env`, and a reset drops every table of the database it names, so the
// app gets an allow-list of the caller's variables (what a process needs to start: the path, the
// home, the locale, the temp directory) and the check's own settings, never the caller's
// `DATABASE_URL`, `DB_WRITE_URL`, `DB_READ_HOSTS` or any other setting.
import { execFileSync } from 'node:child_process'
import { realpathSync } from 'node:fs'
import { join, sep } from 'node:path'

const KEEP = /^(PATH|HOME|USER|LOGNAME|SHELL|TMPDIR|TEMP|TMP|LANG|LANGUAGE|LC_[A-Z]+|TZ|SYSTEMROOT)$/

/** The app's environment: `parent`'s allow-listed variables, then `settings`. */
export function appEnv(parent, settings) {
  const env = Object.fromEntries(Object.entries(parent).filter(([name]) => KEEP.test(name)))
  return { ...env, ...settings }
}

/** The SQLite file the check's own `DATABASE_URL` names in `dir`. */
export const databaseUrl = (dir) => `sqlite://${join(dir, 'order-ops.sqlite')}?mode=rwc`

/**
 * Throws unless `env` can only reach the SQLite file inside `dir`: no `DB_*` variable at all, and
 * a `DATABASE_URL` whose file, with symlinks resolved, lies in `dir`.
 */
export function assertIsolated(env, dir) {
  const stray = Object.keys(env).filter((name) => name.startsWith('DB_'))
  if (stray.length) throw new Error(`the app's environment carries ${stray.join(', ')}`)
  const url = env.DATABASE_URL ?? ''
  if (!url.startsWith('sqlite://')) throw new Error(`the app's DATABASE_URL ${url} isn't a SQLite file`)
  const file = url.slice('sqlite://'.length).split('?')[0]
  const home = realpathSync(dir)
  if (!(realpathSync(join(file, '..')) + sep).startsWith(home + sep)) throw new Error(`the app's database ${file} lies outside ${home}`)
}

/** Resets the app in `dir` (`migrate:fresh --seed`, then the delivery notes), checked first. */
export function reset(bin, dir, env) {
  assertIsolated(env, dir)
  const command = (...args) => execFileSync(bin, args, { cwd: dir, env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] })
  command('migrate:fresh', '--seed', '--force')
  command('order-ops:documents')
  return command
}
