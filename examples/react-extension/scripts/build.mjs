// Builds the screen into one ES module: React and ReactDOM bundled in, the kit left as the import
// backroom serves, no source map. Then the test fixtures, the same way, into `.test-build/`.
//   node scripts/build.mjs               # into package.json's `backroom.out`
//   node scripts/build.mjs --out <dir>   # elsewhere (scripts/check.mjs compares the two)
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { build } from 'esbuild'

const KIT = '/vendor/backroom/kit/v1/kit.js'
const root = resolve(import.meta.dirname, '..')
const pkg = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'))
const flag = process.argv.indexOf('--out')
const out = resolve(root, flag === -1 ? pkg.backroom.out : process.argv[flag + 1])

const options = {
  bundle: true,
  format: 'esm',
  minify: true,
  target: 'es2022',
  jsx: 'automatic',
  define: { 'process.env.NODE_ENV': '"production"' },
  external: [KIT],
  sourcemap: false,
  legalComments: 'none',
  logLevel: 'warning',
  write: false,
  metafile: true,
}

/** Builds `entry` into `file`, after checking it loads nothing but the kit and runs no code from text. */
async function one(entry, file) {
  const result = await build({ ...options, entryPoints: [resolve(root, entry)], outfile: file })
  const [output] = result.outputFiles
  const text = output.text
  const problems = []
  // What the module imports at runtime, as esbuild resolved it: the kit, and nothing else.
  const imports = Object.values(result.metafile.outputs).flatMap((one) => one.imports)
  for (const { path, kind } of imports) if (path !== KIT || kind !== 'import-statement') problems.push(`imports ${path} (${kind})`)
  if (!imports.length) problems.push('never imports the kit')
  for (const [pattern, what] of [[/sourceMappingURL/, 'a source map'], [/process\.env/, '`process.env`'], [/\beval\(/, '`eval(`'], [/new Function\b/, '`new Function`'], [/\bimport\(/, 'a dynamic `import(`']]) {
    if (pattern.test(text)) problems.push(`holds ${what}`)
  }
  if (problems.length) throw new Error(`${entry}: ${problems.join('; ')}`)
  mkdirSync(resolve(file, '..'), { recursive: true })
  writeFileSync(file, output.contents)
  return output.contents.length
}

mkdirSync(out, { recursive: true })
const size = await one('src/product-sheet.tsx', resolve(out, 'product-sheet.js'))
const held = readdirSync(out).filter((name) => !name.startsWith('.'))
if (held.length !== 1 || held[0] !== 'product-sheet.js') {
  console.error(`build: ${out} must hold only product-sheet.js, and holds ${held.join(', ')}`)
  process.exit(1)
}
console.log(`build: ${resolve(out, 'product-sheet.js')} (${size} bytes)`)

const fixtures = resolve(root, '.test-build')
rmSync(fixtures, { recursive: true, force: true })
for (const name of readdirSync(resolve(root, 'test/fixtures')).filter((one) => one.endsWith('.tsx'))) {
  await one(`test/fixtures/${name}`, resolve(fixtures, name.replace(/\.tsx$/, '.js')))
}
