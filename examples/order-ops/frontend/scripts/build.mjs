// Builds the composer into one ES module beside the plain elements: React and ReactDOM bundled in,
// the kit left as the import backroom serves, no source map.
//   node scripts/build.mjs               # into package.json's `backroom.out`
//   node scripts/build.mjs --out <dir>   # elsewhere (scripts/check.mjs compares the two)
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { build } from 'esbuild'

const KIT = '/vendor/backroom/kit/v1/kit.js'
/** What the extension's directory holds: the four entry modules and the stylesheet, nothing else. */
const HELD = ['board.js', 'composer.js', 'ops.css', 'pricing.js', 'review.js']
const root = resolve(import.meta.dirname, '..')
const pkg = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'))
const flag = process.argv.indexOf('--out')
const committed = flag === -1
const out = resolve(root, committed ? pkg.backroom.out : process.argv[flag + 1])

const result = await build({
  entryPoints: [resolve(root, 'src/composer.tsx')],
  outfile: resolve(out, 'composer.js'),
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
})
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
if (problems.length) {
  console.error(`build: src/composer.tsx ${problems.join('; ')}`)
  process.exit(1)
}
mkdirSync(out, { recursive: true })
writeFileSync(resolve(out, 'composer.js'), output.contents)
if (committed) {
  const held = readdirSync(out).filter((name) => !name.startsWith('.')).sort()
  if (held.join() !== HELD.join()) {
    console.error(`build: ${out} must hold ${HELD.join(', ')}, and holds ${held.join(', ')}`)
    process.exit(1)
  }
}
console.log(`build: ${resolve(out, 'composer.js')} (${output.contents.length} bytes)`)
