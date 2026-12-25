// The syntactic positions where English must not be written in the SPA's source. Each
// hit is a string with a letter in JSX text, a JSX string child, a text prop, or a text member of an
// object literal (toasts, confirmations, crumbs, menu items). Text goes through `t()` / `<T>` and
// `ui/../crates/backroom/lang/panel/en.json` instead.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'
import { parseSync } from 'rolldown/experimental'

export const TEXT_PROPS = new Set(['title', 'label', 'description', 'placeholder', 'aria-label', 'alt', 'confirmLabel', 'cancelLabel', 'emptyLabel'])
const LETTER = /\p{L}/u

/** Every `.ts`/`.tsx` file under `dir`. */
function sources(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) return sources(path)
    return /\.tsx?$/.test(name) && !name.endsWith('.d.ts') ? [path] : []
  })
}

/** The texts of the string and template literals `node` may evaluate to (template holes as `{…}`). */
function literalTexts(node) {
  if (!node) return []
  if (node.type === 'Literal' && typeof node.value === 'string') return [node.value]
  if (node.type === 'TemplateLiteral') return [node.quasis.map((quasi) => quasi.value.cooked ?? quasi.value.raw).join('{…}')]
  if (node.type === 'ConditionalExpression') return [...literalTexts(node.consequent), ...literalTexts(node.alternate)]
  if (node.type === 'LogicalExpression') return [...literalTexts(node.left), ...literalTexts(node.right)]
  if (node.type === 'ParenthesizedExpression' || node.type === 'TSAsExpression') return literalTexts(node.expression)
  return []
}

const propName = (key) => (key?.type === 'Identifier' || key?.type === 'JSXIdentifier' ? key.name : key?.type === 'Literal' ? String(key.value) : null)

/** The hits in one file: `{ line, text }`. */
export function lintSource(path, source) {
  const { program, errors } = parseSync(path, source)
  if (errors?.length) throw new Error(`${path}: ${errors[0].message}`)
  const lineOf = (offset) => source.slice(0, offset).split('\n').length
  const hits = []
  const hit = (node, ...texts) => {
    for (const text of texts.flat()) {
      if (text != null && LETTER.test(text)) hits.push({ line: lineOf(node.start), text: text.trim().replace(/\s+/g, ' ') })
    }
  }
  const visit = (node, parent) => {
    if (!node || typeof node.type !== 'string') return
    switch (node.type) {
      case 'JSXText':
        hit(node, node.value)
        break
      case 'JSXExpressionContainer':
        if (parent?.type === 'JSXElement' || parent?.type === 'JSXFragment') hit(node, literalTexts(node.expression))
        break
      case 'JSXAttribute': {
        const name = propName(node.name)
        if (TEXT_PROPS.has(name)) hit(node, node.value?.type === 'JSXExpressionContainer' ? literalTexts(node.value.expression) : literalTexts(node.value))
        break
      }
      case 'Property':
        if (TEXT_PROPS.has(propName(node.key))) hit(node, literalTexts(node.value))
        break
    }
    for (const [key, value] of Object.entries(node)) {
      if (key === 'start' || key === 'end' || key === 'type') continue
      if (Array.isArray(value)) value.forEach((child) => visit(child, node))
      else if (value && typeof value === 'object') visit(value, node)
    }
  }
  visit(program, null)
  return hits
}

/** Every hit under `ui/src`, as `file:line: text`. */
export function lint(root) {
  const src = join(root, 'src')
  return sources(src).flatMap((path) => lintSource(path, readFileSync(path, 'utf8')).map(({ line, text }) => ({ file: relative(src, path), line, text })))
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const hits = lint(new URL('..', import.meta.url).pathname)
  for (const { file, line, text } of hits) console.log(`${file}:${line}: ${text}`)
  console.log(`${hits.length} hits`)
}
