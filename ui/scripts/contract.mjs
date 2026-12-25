// The SPA's side of the wire contract (src/api/contract.schema.json, which
// `UPDATE_GOLDEN=1 cargo test -p backroom-contract` writes from the Rust DTOs).
//   node scripts/contract.mjs              rewrites src/api/wire.generated.ts (`npm run contract:gen`)
//   node scripts/contract.mjs --check      fails when wire.generated.ts is stale
//   node scripts/contract.mjs --self-test  runs the shared route vectors through the matcher
//   node scripts/contract.mjs --print --bundle FILE   prints the types another bundle generates
//                                          (`scripts/wire-same.py --ts` compares two bundles' types)
import { readFileSync, writeFileSync } from 'node:fs'
import { compile } from 'json-schema-to-typescript'
import { expect, find, label } from './contract-routes.mjs'

const schemaPath = new URL('../src/api/contract.schema.json', import.meta.url)
const generatedPath = new URL('../src/api/wire.generated.ts', import.meta.url)
const vectorsPath = new URL('../../crates/backroom-contract/route_vectors.json', import.meta.url)

const BANNER = '// Generated from contract.schema.json by `npm run contract:gen`. Do not edit.'

const ANNOTATIONS = new Set(['description', 'title', 'default', 'examples', 'deprecated', 'readOnly', 'writeOnly', '$comment'])

/**
 * Marks each schema that allows any JSON value (one with annotations only, a Rust
 * `serde_json::Value`) as `unknown`, which json-schema-to-typescript would otherwise type as an
 * object.
 */
function anyAsUnknown(schema) {
  if (!schema || typeof schema !== 'object' || Array.isArray(schema)) return
  if (Object.keys(schema).every((key) => ANNOTATIONS.has(key))) {
    schema.tsType = 'unknown'
    return
  }
  for (const key of ['items', 'additionalProperties', 'not']) anyAsUnknown(schema[key])
  for (const key of ['allOf', 'anyOf', 'oneOf', 'prefixItems']) for (const member of schema[key] ?? []) anyAsUnknown(member)
  for (const value of Object.values(schema.properties ?? {})) anyAsUnknown(value)
}

/** The TypeScript for every `$def` of the bundle at `path` (the checked-in one by default). */
export async function generate(path = schemaPath) {
  const bundle = JSON.parse(readFileSync(path, 'utf8'))
  for (const def of Object.values(bundle.$defs)) anyAsUnknown(def)
  const ts = await compile(bundle, 'BackroomWire', {
    bannerComment: BANNER,
    unreachableDefinitions: true,
    additionalProperties: false,
    strictIndexSignatures: false,
    style: { semi: false, singleQuote: true, printWidth: 120 },
  })
  // The root names no shape of its own (its `$defs` are the types), so its interface goes.
  const root = /\nexport interface BackroomWire \{\n(?:.*\n)*?\}\n/.exec(ts)
  if (!root) throw new Error('contract.mjs: the generated root `BackroomWire` block changed shape; update the script')
  let out = ts.slice(0, root.index) + ts.slice(root.index + root[0].length)
  // The client's parsed number (`tsType: "ClientNum"` on `Num`).
  if (/\bClientNum\b/.test(out)) out = out.replace(`${BANNER}\n`, `${BANNER}\nimport type { ClientNum } from './num'\n`)
  return out
}

function selfTest() {
  const bundle = JSON.parse(readFileSync(schemaPath, 'utf8'))
  const vectors = JSON.parse(readFileSync(vectorsPath, 'utf8'))
  const failures = []
  for (const vector of vectors) {
    const found = find(bundle, vector.method, vector.path, vector.mount)
    const got = found.skip ? 'skip' : found.entry ? label(found.entry) : found.methodNotAllowed ? '405' : null
    if (got !== vector.expect) failures.push(`${vector.method} ${vector.path} (${vector.mount}): expected ${vector.expect}, found ${got}`)
    if (vector.status && found.entry) {
      const defs = JSON.stringify(expect(bundle, found.entry, vector.status, vector.mount)?.defs ?? null)
      if (defs !== JSON.stringify(vector.defs)) failures.push(`${vector.method} ${vector.path} (${vector.mount}) ${vector.status}: expected ${JSON.stringify(vector.defs)}, found ${defs}`)
    }
  }
  if (failures.length) {
    console.error(`contract.mjs: the matcher disagrees with route_vectors.json:\n${failures.join('\n')}`)
    process.exit(1)
  }
  return vectors.length
}

const args = process.argv.slice(2)
const check = args.includes('--check')
const self = args.includes('--self-test')
const print = args.includes('--print')
if (print) {
  const at = args.indexOf('--bundle')
  if (at < 0 || !args[at + 1]) throw new Error('contract.mjs: --print needs --bundle FILE')
  process.stdout.write(await generate(args[at + 1]))
}
if (self) console.log(`wire contract: ${selfTest()} route vectors agree`)
if (check) {
  const fresh = await generate()
  const onDisk = readFileSync(generatedPath, 'utf8')
  if (fresh !== onDisk) {
    console.error(
      'src/api/wire.generated.ts is stale. Regenerate the bundle with `UPDATE_GOLDEN=1 cargo test -p backroom-contract`, ' +
        'then the types with `npm run contract:gen`.',
    )
    process.exit(1)
  }
  console.log('wire contract: wire.generated.ts is fresh')
}
if (!check && !self && !print) {
  writeFileSync(generatedPath, await generate())
  console.log('wrote src/api/wire.generated.ts')
}
