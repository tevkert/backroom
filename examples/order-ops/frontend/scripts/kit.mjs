// Stages `_kit/`, the kit with its declarations and test harness, for the type-check and the tests.
// In an app, `package.json`'s `backroom.kit` names the `extensions/_kit/` that `backroom:extension`
// keeps, and this copies it. Here, without one, it copies backroom's UI build (`ui/dist`, after
// `npm run build` there).
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs'

const root = new URL('../', import.meta.url)
const pkg = JSON.parse(readFileSync(new URL('package.json', root), 'utf8'))
const kit = new URL('_kit/', root)
const names = ['kit.js', 'kit.d.ts', 'abi.d.ts', 'testing.js', 'testing.d.ts']
/** Each file's source, by its name in `_kit/`. @type {Record<string, URL>} */
const files = {}
if (pkg.backroom?.kit) {
  const from = new URL(pkg.backroom.kit.replace(/\/?$/, '/'), root)
  for (const name of names) files[name] = new URL(name, from)
} else {
  const dist = new URL('../../ui/dist/', root)
  files['kit.js'] = new URL('public/kit/v1/kit.js', dist)
  for (const name of names.slice(1)) files[name] = new URL(`authoring/kit/v1/${name}`, dist)
}
const missing = Object.values(files).filter((url) => !existsSync(url))
if (missing.length) {
  const fix = pkg.backroom?.kit ? 'run `backroom:extension` in your app first' : 'run `npm run build` in ui/ first'
  console.error(`kit: missing ${missing.map((url) => url.pathname).join(', ')}: ${fix}`)
  process.exit(1)
}
rmSync(kit, { recursive: true, force: true })
mkdirSync(kit, { recursive: true })
for (const [name, url] of Object.entries(files)) copyFileSync(url, new URL(name, kit))
console.log(`kit: staged ${names.join(', ')} in _kit/`)
