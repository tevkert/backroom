// The SPA bundle's size, gzip -9: the JavaScript a first page load runs (`app.js` and the chunks
// it loads up front, the distribution's `entries.script` and `entries.preload`), all JavaScript
// (with the parts loaded on demand), and the initial figure's change since the size recorded at the
// last milestone. It reports and fails only when asked to hold a budget, which applies to the
// initial figure. The extension kit's gzip -9 size is printed too, without a budget. A part loaded on
// demand that has a limit of its own is held to it every time.
//
//   npm run size                      # print
//   npm run size -- --budget 4096     # print; exit 1 when the initial JS grew more than 4096 bytes
//   npm run size -- --record          # record the current sizes as the baseline (at a milestone merge)

import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'

const dist = new URL('../dist/', import.meta.url)
const manifestFile = new URL('distribution.json', dist)
if (!existsSync(manifestFile)) {
  console.error('ui/dist/distribution.json is missing: run `npm run build` first')
  process.exit(2)
}
const { entries, files } = JSON.parse(readFileSync(manifestFile, 'utf8'))
const gzipped = (path) => gzipSync(readFileSync(new URL(path, dist)), { level: 9 }).length
const sum = (paths) => paths.reduce((total, path) => total + gzipped(path), 0)
const baselineFile = new URL('../size-baseline.json', import.meta.url)
const initialPaths = [entries.script, ...(entries.preload ?? [])]
const bytes = sum(initialPaths)
const allPaths = files.filter((file) => file.role === 'public' && file.path.startsWith('public/app/') && file.path.endsWith('.js')).map((file) => file.path)
const total = sum(allPaths)
const parts = `${initialPaths.length} file${initialPaths.length === 1 ? '' : 's'}`
const all = `all JS gzip -9: ${total} bytes (${allPaths.length} files, the parts loaded on demand included)`
const kit = `kit.js gzip -9: ${gzipped(entries.kit)} bytes`

// The most a part loaded on demand may weigh: what a click on its button makes a person wait for.
const LIMITS = { AssistantDrawer: 15 * 1024 }
for (const [name, limit] of Object.entries(LIMITS)) {
  const chunks = allPaths.filter((path) => path.slice(path.lastIndexOf('/') + 1).startsWith(`${name}-`))
  const weight = sum(chunks)
  if (chunks.length !== 1 || initialPaths.includes(chunks[0])) {
    console.error(`${name}: expected one file that a page load leaves out, found ${chunks.join(', ') || 'none'}`)
    process.exitCode = 1
  } else if (weight > limit) {
    console.error(`over its limit: ${name} is ${weight} bytes, more than the ${limit} allowed`)
    process.exitCode = 1
  } else {
    console.log(`${name} gzip -9: ${weight} of at most ${limit} bytes`)
  }
}

let baseline = null
try {
  baseline = JSON.parse(readFileSync(baselineFile, 'utf8'))
} catch {
  // No baseline yet: print the sizes alone.
}

if (process.argv.includes('--record')) {
  const at = process.argv[process.argv.indexOf('--record') + 1]
  writeFileSync(baselineFile, `${JSON.stringify({ bytes, total, at: at && !at.startsWith('-') ? at : null }, null, 2)}\n`)
  console.log(`initial JS gzip -9: ${bytes} bytes (${parts}, recorded as the baseline)`)
  console.log(all)
  console.log(kit)
} else if (baseline) {
  // `bytes` is the initial JS (until the bundle was split, all of it was `app.js`).
  const delta = bytes - baseline.bytes
  const sign = delta > 0 ? '+' : ''
  console.log(`initial JS gzip -9: ${bytes} bytes (${parts}; ${sign}${delta} since ${baseline.at ?? 'the baseline'}, ${baseline.bytes} bytes)`)
  const totalDelta = typeof baseline.total === 'number' ? total - baseline.total : total - baseline.bytes
  console.log(`${all}; ${totalDelta > 0 ? '+' : ''}${totalDelta} since the baseline`)
  console.log(kit)
  const flag = process.argv.indexOf('--budget')
  if (flag !== -1) {
    const budget = Number(process.argv[flag + 1])
    if (!Number.isInteger(budget) || budget < 0) {
      console.error('--budget takes a number of bytes')
      process.exit(2)
    }
    if (delta > budget) {
      console.error(`over budget: +${delta} bytes is more than the ${budget} allowed`)
      process.exit(1)
    }
    console.log(`within budget: ${budget - delta} of ${budget} bytes left`)
  }
} else {
  console.log(`initial JS gzip -9: ${bytes} bytes (${parts})`)
  console.log(all)
  console.log(kit)
}
