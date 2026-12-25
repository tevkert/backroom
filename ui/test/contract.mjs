// Checks the suite's scripted API replies against the wire contract (src/api/contract.schema.json),
// as the Rust harness checks the server's: the reply a test scripts must be one the server could
// send. Test-only: nothing under src/ imports this, Ajv or the schema at run time.
import { readFileSync } from 'node:fs'
import Ajv2020 from 'ajv/dist/2020.js'
import addFormats from 'ajv-formats'
import { expect, find, label } from '../scripts/contract-routes.mjs'

export const bundle = JSON.parse(readFileSync(new URL('../src/api/contract.schema.json', import.meta.url), 'utf8'))

// `verbose` puts each failed union's members and value on its error, for `explain()`, which checks
// the branches again with every error reported (`allErrors`), so a branch whose tag doesn't match
// says so even when a required key is missing first.
function make(options) {
  const ajv = new Ajv2020({ strict: true, allowUnionTypes: true, verbose: true, ...options })
  addFormats(ajv)
  // schemars' numeric formats only name the Rust type; `minimum` and the type do the checking.
  for (const format of ['int8', 'int16', 'int32', 'int64', 'uint8', 'uint16', 'uint32', 'uint64', 'uint', 'int', 'float', 'double']) {
    ajv.addFormat(format, true)
  }
  for (const keyword of ['x-routes', 'x-errors', 'tsType']) ajv.addKeyword(keyword)
  ajv.addSchema(bundle)
  return ajv
}
const ajv = make({})
const thorough = make({ allErrors: true })

const validators = new Map()
function validator(def) {
  if (!validators.has(def)) {
    const validate = ajv.getSchema(`${bundle.$id}#/$defs/${def}`)
    if (!validate) throw new Error(`the wire contract has no $def \`${def}\``)
    validators.set(def, validate)
  }
  return validators.get(def)
}
// Compiled up front: compiling a large `$def` on a reply's first check takes tens of milliseconds,
// which would delay that reply and upset a test's timing.
for (const def of Object.keys(bundle.$defs)) validator(def)

// Where each schema object sits in the bundle, so a failed union's branches can be checked one by
// one: Ajv names an error's schema by its path inside the `$def` it was raised in, not the bundle.
const pointers = new Map()
;(function walk(node, pointer) {
  if (!node || typeof node !== 'object') return
  if (!Array.isArray(node)) pointers.set(node, pointer)
  for (const [key, value] of Object.entries(node)) walk(value, `${pointer}/${key.replaceAll('~', '~0').replaceAll('/', '~1')}`)
})(bundle, '')

const depth = (error) => error.instancePath.split('/').length

/** Whether `path` is one step below `at` (a JSON pointer). */
const child = (path, at) => path.startsWith(`${at}/`) && !path.slice(at.length + 1).includes('/')

/**
 * The error that explains a failure. For a failed `oneOf` / `anyOf`, the branch the value was
 * meant for (the one whose tags match, or the only one whose required keys are all there) explains
 * it better than the union does, so its plainest error is reported instead. The same rule as the
 * Rust harness's. Each branch is checked again on its own: the union's own error list stops at a
 * branch's first error, and an error inside a `$ref` doesn't say which branch it came from.
 */
export function explain(errors) {
  // The errors nearest the root are the plainest; a union among them is the outermost one there
  // (Ajv reports it after its branches' errors).
  const least = Math.min(...errors.map(depth))
  const shallow = errors.filter((error) => depth(error) === least)
  const top = shallow.findLast((error) => error.keyword === 'oneOf' || error.keyword === 'anyOf')
  if (!top) return shallow[0]
  // Two branches of a `oneOf` that both match: no one branch is to blame, the union is.
  if (top.params?.passingSchemas) return top
  const base = pointers.get(top.parentSchema)
  if (base === undefined) return top
  const at = top.instancePath
  const branches = new Map()
  top.schema.forEach((_, index) => {
    const validate = thorough.getSchema(`${bundle.$id}#${base}/${top.keyword}/${index}`)
    if (!validate(top.data)) branches.set(index, validate.errors.map((error) => ({ ...error, instancePath: at + error.instancePath })))
  })
  let candidates = [...branches.keys()].filter((i) => !branches.get(i).some((e) => e.keyword === 'type' && e.instancePath === at))
  if (candidates.length > 1) {
    candidates = candidates.filter((i) => !branches.get(i).some((e) => (e.keyword === 'const' || e.keyword === 'enum') && child(e.instancePath, at)))
  }
  if (candidates.length > 1) {
    candidates = candidates.filter((i) => !branches.get(i).some((e) => e.keyword === 'required' && e.instancePath === at))
  }
  return candidates.length === 1 ? explain(branches.get(candidates[0])) : top
}

function describe(error) {
  const extra = error.keyword === 'unevaluatedProperties' ? ` ('${error.params.unevaluatedProperty}' was unexpected)` : ''
  return { pointer: error.instancePath || '/', schemaPath: error.schemaPath, message: `${error.message}${extra}` }
}

/** Why `value` doesn't match `def`, or null when it does. */
export function checkValue(def, value) {
  const validate = validator(def)
  if (validate(value)) return null
  return { def, ...describe(explain(validate.errors)) }
}

function isJson(contentType) {
  const media = (contentType ?? '').split(';')[0].trim().toLowerCase()
  return media === 'application/json' || (media.startsWith('application/') && media.endsWith('+json'))
}

/**
 * Why a scripted reply breaks the contract, or null. `url` is the request's URL as the SPA sent
 * it; only paths under `apiBase` (the bootstrap's, the session mount) are checked. `text` is the
 * body as sent (`undefined` for none).
 */
export function check({ apiBase, method, url, status, contentType, text }) {
  if (method.toUpperCase() === 'HEAD') return null
  const parsed = new URL(url, 'http://localhost')
  const base = apiBase.replace(/\/$/, '')
  if (parsed.pathname !== base && !parsed.pathname.startsWith(`${base}/`)) return null
  const path = parsed.pathname.slice(base.length) + parsed.search
  const empty = text === undefined || text === null || text === ''
  const fail = (route, def, problem) => ({ route, def, pointer: '', schemaPath: '', ...problem })
  // A `204` or `304` has no body on the wire, whatever its content type.
  if ((status === 204 || status === 304) && !empty) {
    return fail(null, null, { message: `a ${status} has no body, and the reply scripts one` })
  }
  if (!isJson(contentType)) return null
  const found = find(bundle, method, path, 'session')
  if (found.skip) return null
  let route
  let expected
  if (found.entry) {
    route = label(found.entry)
    expected = expect(bundle, found.entry, status, 'session')
  } else if (found.methodNotAllowed) {
    route = `${method} (no such method)`
    expected = status === 405 ? { defs: ['LaravelError'] } : null
  } else {
    return fail(null, null, { message: 'route not in the contract' })
  }
  if (!expected) return fail(route, null, { message: `status ${status} not in the contract for ${route}` })
  if (expected.any || expected.unchecked) return null
  if (expected.empty) return empty ? null : fail(route, '(no body)', { message: 'this status has no body, and the reply has one' })
  let value
  try {
    value = JSON.parse(text)
  } catch (error) {
    return fail(route, expected.defs.join(' | '), { message: `unparseable JSON body (${error.message}); mark a deliberately broken reply \`__unchecked: true\`` })
  }
  const failures = []
  for (const def of expected.defs) {
    const failure = checkValue(def, value)
    if (!failure) return null
    failures.push(failure)
  }
  // The one that got furthest into the body explains it best. `describe()` writes the root as `/`,
  // which is no deeper than the body itself, so it must not tie with `/data`.
  const steps = (pointer) => (pointer === '/' ? 0 : pointer.split('/').length - 1)
  const best = failures.reduce((a, b) => (steps(b.pointer) > steps(a.pointer) ? b : a))
  return { route, ...best }
}

/** A violation, as the test's failure message prints it. */
export function format(violation) {
  return [
    `  request: ${violation.request}`,
    `    route:  ${violation.route ?? '(none)'}`,
    `    status: ${violation.status} → ${violation.def ?? '(nothing)'}`,
    violation.pointer ? `    at:     ${violation.pointer} (schema ${violation.schemaPath})` : null,
    `    error:  ${violation.message}`,
  ]
    .filter(Boolean)
    .join('\n')
}
