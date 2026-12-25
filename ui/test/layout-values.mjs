// Where each actor's manifest places every field: per resource, the projected `layout` and each
// field's name, in order, with the `x-admin` keys that place it (`panel`, `tab`, `span`). Shapes
// can't see a field that moved, and geometry against an older server can't either, so two
// checkouts' outputs are compared value by value. Not part of `npm test`.
//
//   # Tokens from the demo (`cargo run -- backroom:token user:1 --kind human --role admin`, ..),
//   # as {"label": "bkrm_.."} in a file:
//   BASE_URL=http://127.0.0.1:8000 TOKENS=$SCRATCH/tokens.json node test/layout-values.mjs capture $SCRATCH/values-main.json
//   node test/layout-values.mjs compare $SCRATCH/values-main.json $SCRATCH/values-branch.json [products]
//
// `compare` prints every difference and exits 1 when one is outside the resources named after the
// two files.
import { readFileSync, writeFileSync } from 'node:fs'

const [mode, first, second, ...allowed] = process.argv.slice(2)

function placement(resource) {
  return {
    layout: resource.layout,
    fields: (resource.fields ?? []).map((field) => {
      const hints = field['x-admin'] ?? {}
      return { name: hints.name, panel: hints.panel ?? null, tab: hints.tab ?? null, span: hints.span ?? null }
    }),
  }
}

async function capture(out) {
  const base = (process.env.BASE_URL ?? 'http://127.0.0.1:8000').replace(/\/$/, '')
  const tokens = JSON.parse(readFileSync(process.env.TOKENS, 'utf8'))
  const result = {}
  for (const [label, token] of Object.entries(tokens)) {
    const response = await fetch(`${base}/api/admin/v2/schema`, { headers: { Authorization: `Bearer ${token}`, Accept: 'application/json' } })
    if (!response.ok) throw new Error(`${label}: /schema answered ${response.status}`)
    const schema = await response.json()
    const resources = {}
    for (const resource of schema.resources) resources[resource.slug] = placement(resource)
    if (Object.keys(resources).length === 0) throw new Error(`${label}: no resources`)
    result[label] = resources
  }
  writeFileSync(out, `${JSON.stringify(result, null, 2)}\n`)
  console.log(`layout values: ${Object.keys(result).length} actors -> ${out}`)
}

function compare(a, b) {
  const was = JSON.parse(readFileSync(a, 'utf8'))
  const now = JSON.parse(readFileSync(b, 'utf8'))
  let outside = 0
  let inside = 0
  const actors = new Set([...Object.keys(was), ...Object.keys(now)])
  for (const actor of actors) {
    const slugs = new Set([...Object.keys(was[actor] ?? {}), ...Object.keys(now[actor] ?? {})])
    for (const slug of slugs) {
      const before = JSON.stringify(was[actor]?.[slug] ?? null)
      const after = JSON.stringify(now[actor]?.[slug] ?? null)
      if (before === after) continue
      const expected = allowed.includes(slug)
      if (expected) inside += 1
      else outside += 1
      console.log(`${expected ? 'expected' : 'UNEXPECTED'} ${actor} ${slug}`)
      const oldFields = was[actor]?.[slug]?.fields ?? []
      const newFields = now[actor]?.[slug]?.fields ?? []
      const names = [...new Set([...oldFields, ...newFields].map((field) => field.name))]
      for (const name of names) {
        const x = JSON.stringify(oldFields.find((field) => field.name === name) ?? null)
        const y = JSON.stringify(newFields.find((field) => field.name === name) ?? null)
        if (x !== y) console.log(`  field ${name}: ${x} -> ${y}`)
      }
      if (oldFields.map((field) => field.name).join() !== newFields.map((field) => field.name).join()) console.log('  field order changed')
      if (JSON.stringify(was[actor]?.[slug]?.layout) !== JSON.stringify(now[actor]?.[slug]?.layout)) {
        console.log(`  layout: ${JSON.stringify(was[actor]?.[slug]?.layout)}\n       -> ${JSON.stringify(now[actor]?.[slug]?.layout)}`)
      }
    }
  }
  console.log(`layout values: ${inside} expected and ${outside} unexpected differences`)
  process.exit(outside > 0 ? 1 : 0)
}

if (mode === 'capture') await capture(first)
else if (mode === 'compare') compare(first, second)
else {
  console.error('usage: node test/layout-values.mjs capture <out> | compare <a> <b> [slug ...]')
  process.exit(2)
}
