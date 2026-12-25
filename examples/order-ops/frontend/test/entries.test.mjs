// Each ops module is an entry of its own: it imports the kit and nothing else, so no page loads one
// element's module through another's (a second copy would define its tag twice).
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { test } from 'node:test'

const KIT = '/vendor/backroom/kit/v1/kit.js'
const OPS = new URL('../../extensions/ops/', import.meta.url)

/** Every module specifier `source` imports, statically or dynamically (JSDoc's type imports, in
 * comments, aren't imports). */
export function imported(text) {
  const source = text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:'"`\\])\/\/.*$/gm, '$1')
  const found = []
  for (const match of source.matchAll(/\bimport\s*(?:[\w*{}\s,$]+?\s*from\s*)?["']([^"']+)["']/g)) found.push(match[1])
  for (const match of source.matchAll(/\bimport\s*\(\s*([^)]*)\)/g)) found.push(`import(${match[1].trim()})`)
  for (const match of source.matchAll(/\bexport\s*(?:\*|\{[^}]*\})\s*from\s*["']([^"']+)["']/g)) found.push(match[1])
  return found
}

test('each ops module imports the kit and nothing else', () => {
  const modules = readdirSync(OPS).filter((name) => name.endsWith('.js'))
  assert.deepEqual(modules.sort(), ['board.js', 'composer.js', 'pricing.js', 'review.js'])
  for (const name of modules) {
    const others = imported(readFileSync(new URL(name, OPS), 'utf8')).filter((specifier) => specifier !== KIT)
    assert.deepEqual(others, [], `${name} imports only the kit`)
  }
})

test('the import scan sees each form of import', () => {
  const source = `import * as kit from '${KIT}'\nimport './review.js'\nimport{a as b}from"./x.js";export * from './y.js'\nconst z = import('./z.js')\n/** @type {import("./t.js").T} */\n// import './c.js'`
  assert.deepEqual(imported(source).sort(), [KIT, './review.js', './x.js', './y.js', "import('./z.js')"].sort())
})
