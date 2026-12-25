// Builds the extension kit: `kit.js` and `testing.js` (Vite library mode, ES2022, minified, nothing
// external), and `kit.d.ts`, `abi.d.ts` and `testing.d.ts` (tsc), then checks the declarations.
//   node scripts/kit.mjs          # into kit-stage/, which scripts/dist.mjs assembles into the distribution
//   node scripts/kit.mjs --test   # into test-dist/kit/v1 (after `vite build --mode test`)
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { build } from 'vite'
import { recordModules } from './notices.mjs'

const test = process.argv.includes('--test')
const stage = resolve('kit-stage')
const types = resolve('kit-types')
rmSync(stage, { recursive: true, force: true })
rmSync(types, { recursive: true, force: true })

// A production build records each module's bundled modules for the third-party notices. The
// inventory pins this file's SHA-256: after editing it, run `node scripts/notices.mjs --draft`.
for (const [entry, name, label] of [['src/extensions/kit.ts', 'kit.js', 'kit'], ['src/extensions/kit-testing.ts', 'testing.js', 'kit-testing']]) {
  await build({
    configFile: false,
    logLevel: 'warn',
    // Nothing is discovered: no PostCSS config, no `.env` file.
    envDir: false,
    css: { postcss: { plugins: [] } },
    plugins: test ? [] : [recordModules(label)],
    build: { lib: { entry, formats: ['es'], fileName: () => name }, outDir: stage, emptyOutDir: false, minify: true, target: 'es2022', copyPublicDir: false, rolldownOptions: { output: { minify: true } } },
  })
}

const tsc = spawnSync('npx', ['tsc', '-p', 'tsconfig.kit.json'], { stdio: 'inherit', shell: process.platform === 'win32' })
if (tsc.status !== 0) process.exit(tsc.status ?? 1)
const declarations = { 'abi.d.ts': 'abi.d.ts', 'kit.d.ts': 'kit.d.ts', 'testing.d.ts': 'kit-testing.d.ts' }
for (const [name, emitted] of Object.entries(declarations)) writeFileSync(join(stage, name), readFileSync(join(types, 'extensions', emitted)))
rmSync(types, { recursive: true, force: true })

// The three files stand alone: they import nothing but each other, and `abi.d.ts` promises no value.
const problems = []
for (const name of Object.keys(declarations)) {
  const text = readFileSync(join(stage, name), 'utf8')
  for (const [, specifier] of text.matchAll(/(?:from|import\()\s*['"]([^'"]+)['"]/g)) if (specifier !== './abi.js') problems.push(`${name} imports ${specifier}`)
}
if (/export declare (const|let|var|function|class)\b/.test(readFileSync(join(stage, 'abi.d.ts'), 'utf8'))) problems.push('abi.d.ts declares a runtime value')
if (problems.length) {
  console.error(`kit: ${problems.join('; ')}`)
  process.exit(1)
}

/** Writes `files` into `dir` when their bytes changed, and removes the rest. */
function sync(dir, files) {
  mkdirSync(dir, { recursive: true })
  for (const [name, data] of files) {
    const path = join(dir, name)
    if (!existsSync(path) || !readFileSync(path).equals(data)) writeFileSync(path, data)
  }
  for (const name of readdirSync(dir)) if (!files.has(name)) rmSync(join(dir, name), { force: true })
}

// The jsdom suite's harness beside its bundle. A production build leaves `kit-stage/` for
// `scripts/dist.mjs`, which assembles it into the distribution and removes it.
if (test) {
  sync(resolve('test-dist/kit/v1'), new Map(readdirSync(stage).map((name) => [name, readFileSync(join(stage, name))])))
  rmSync(stage, { recursive: true, force: true })
}
