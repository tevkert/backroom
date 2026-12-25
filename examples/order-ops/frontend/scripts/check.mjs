// CI: stage the kit, type-check the composer and the plain elements, build into a temporary
// directory and require the committed bundle's bytes, require the glue to be the recipe's own
// copy, then run the tests against the committed modules.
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
run('node_modules/typescript/bin/tsc', '-p', '../extensions/jsconfig.json')
const glue = resolve(root, 'src/react-element.tsx')
const recipe = resolve(root, '../../react-extension/src/react-element.tsx')
if (sha(glue) !== sha(recipe)) {
  console.error(`check: ${glue} isn't the recipe's copy (${recipe}): copy it again`)
  process.exit(1)
}
const fresh = mkdtempSync(join(tmpdir(), 'backroom-order-ops-'))
try {
  run('scripts/build.mjs', '--out', fresh)
  const committed = resolve(root, pkg.backroom.out, 'composer.js')
  if (sha(join(fresh, 'composer.js')) !== sha(committed)) {
    console.error(`check: ${committed} isn't what the sources build: run \`npm run build\` and commit it`)
    process.exit(1)
  }
  console.log('check: the committed bundle is what the sources build, and the glue is the recipe\'s')
} finally {
  rmSync(fresh, { recursive: true, force: true })
}
run('--test', 'test/*.test.mjs')
