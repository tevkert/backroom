// CI: stage the kit, type-check, build into a temporary directory and require the same bytes as
// the committed bundle, then run the tests against the committed bundle.
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const root = resolve(import.meta.dirname, '..')
const run = (...args) => {
  const step = spawnSync(process.execPath, args, { cwd: root, stdio: 'inherit' })
  if (step.status !== 0) process.exit(step.status ?? 1)
}
const pkg = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'))
const sha = (path) => createHash('sha256').update(readFileSync(path)).digest('hex')

run('scripts/kit.mjs')
run('node_modules/typescript/bin/tsc', '-p', '.')
const fresh = mkdtempSync(join(tmpdir(), 'backroom-recipe-'))
try {
  run('scripts/build.mjs', '--out', fresh)
  const committed = resolve(root, pkg.backroom.out, 'product-sheet.js')
  if (sha(join(fresh, 'product-sheet.js')) !== sha(committed)) {
    console.error(`check: ${committed} isn't what the sources build: run \`npm run build\` and commit it`)
    process.exit(1)
  }
  console.log('check: the committed bundle is what the sources build')
} finally {
  rmSync(fresh, { recursive: true, force: true })
}
run('--test', 'test/*.test.mjs')
