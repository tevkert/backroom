// Runs the SPA jsdom suite across parallel shards after a single test build.
//   node scripts/test.mjs          # auto shard count (up to 8)
//   SPA_SHARDS=4 node scripts/test.mjs
//   SPA_CONTRACT=report node scripts/test.mjs   # list wire contract violations per route
//   SPA_CONTRACT=report SPA_CONTRACT_BURNDOWN=1 node scripts/test.mjs   # …and pass despite them
import { availableParallelism, tmpdir } from 'node:os'
import { spawn, spawnSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'

// The wire contract first: the generated types are fresh, and the matcher agrees with the Rust one.
const contract = spawnSync(process.execPath, ['scripts/contract.mjs', '--check', '--self-test'], { stdio: 'inherit' })
if (contract.status !== 0) process.exit(contract.status ?? 1)
// The distribution's checks and crate sync, against synthetic distributions.
const dist = spawnSync(process.execPath, ['scripts/dist.mjs', '--self-test'], { stdio: 'inherit' })
if (dist.status !== 0) process.exit(dist.status ?? 1)

const vite = spawnSync('npx', ['vite', 'build', '--mode', 'test', '--logLevel', 'warn'], {
  stdio: 'inherit',
  shell: process.platform === 'win32',
})
if (vite.status !== 0) process.exit(vite.status ?? 1)
// The extension kit and its harness, beside the bundle (`test-dist/kit/v1`).
const kit = spawnSync(process.execPath, ['scripts/kit.mjs', '--test'], { stdio: 'inherit' })
if (kit.status !== 0) process.exit(kit.status ?? 1)

// Each jsdom shard peaks near 0.3 GB; more shards than cores only add start-up time.
const shards = Math.max(1, Number(process.env.SPA_SHARDS) || Math.min(availableParallelism(), 8))
const started = performance.now()
// Each shard writes its wire contract summary here.
const summaries = mkdtempSync(join(tmpdir(), 'backroom-spa-'))
const summaryOf = (k) => join(summaries, `shard-${k}.json`)

function runShard(k) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, ['--test', 'test/spa.test.mjs'], {
      env: { ...process.env, NODE_OPTIONS: '--max-old-space-size=2048', SPA_SHARD: `${k}/${shards}`, SPA_CONTRACT_OUT: summaryOf(k) },
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let out = ''
    let err = ''
    child.stdout.on('data', (chunk) => { out += chunk })
    child.stderr.on('data', (chunk) => { err += chunk })
    child.on('close', (code) => resolve({ k, code: code ?? 1, out, err }))
  })
}

const results = await Promise.all(Array.from({ length: shards }, (_, i) => runShard(i + 1)))

let tests = 0
let pass = 0
let fail = 0
let fallbacks = 0
const violations = []
const fallbackPairs = []
let exitCode = 0
for (const r of results) {
  const count = (label) => Number(r.out.match(new RegExp(`(?:ℹ|#) ${label} (\\d+)`))?.[1] ?? 0)
  tests += count('tests')
  pass += count('pass')
  fail += count('fail')
  try {
    const summary = JSON.parse(readFileSync(summaryOf(r.k), 'utf8'))
    fallbacks += summary.fallbacks.length
    fallbackPairs.push(...summary.fallbacks)
    violations.push(...summary.violations)
  } catch {
    // A shard that died before its summary; its failure is reported below.
  }
  if (r.code !== 0) {
    exitCode = r.code
    process.stderr.write(`\n--- shard ${r.k}/${shards} failed (exit ${r.code}) ---\n${r.out}${r.err}`)
  }
}

rmSync(summaries, { recursive: true, force: true })
const elapsed = ((performance.now() - started) / 1000).toFixed(2)
console.log(`SPA suite (${shards} shards): ${pass}/${tests} passed, ${fail} failed in ${elapsed}s`)
console.log(`SPA contract: ${fallbacks} unscripted replies (fallback, once per test and route)`)
// Every request a test sends is scripted (`incidental()` answers the shell's own reads), so the
// fallback, which the contract can't check, stays unused.
const FALLBACK_PIN = 0
if (fallbacks > FALLBACK_PIN) {
  console.error(`SPA contract: ${fallbacks} unscripted replies, more than the ${FALLBACK_PIN} pinned; script them (or answer with incidental()):`)
  for (const pair of [...fallbackPairs].sort()) console.error(`  ${pair}`)
  exitCode ||= 1
}
if (process.env.SPA_CONTRACT === 'report') {
  const byRoute = new Map()
  for (const v of violations) {
    const key = `${v.route ?? v.request} ${v.status} → ${v.def ?? '-'}: ${v.message}`
    byRoute.set(key, (byRoute.get(key) ?? 0) + 1)
  }
  console.log(`SPA contract: ${violations.length} violations`)
  for (const [key, n] of [...byRoute].sort()) console.log(`  ${n}× ${key}`)
  const routes = new Map()
  for (const pair of fallbackPairs) {
    const route = pair.split(' :: ').at(-1)
    routes.set(route, (routes.get(route) ?? 0) + 1)
  }
  if (process.env.SPA_CONTRACT_DETAIL) for (const v of violations) console.log(`  [${v.test}] ${v.request} ${v.status}: ${v.message} ${v.pointer ?? ''}`)
  console.log('SPA contract: fallbacks by route')
  for (const [route, n] of [...routes].sort((a, b) => b[1] - a[1])) console.log(`  ${n}× ${route}`)
  // Report mode lists the violations instead of failing each test, so a variable left set in a
  // shell or CI would let a broken fixture through. Only a burn-down says it means to pass.
  if (violations.length && !process.env.SPA_CONTRACT_BURNDOWN) {
    console.error(`SPA contract: report mode recorded ${violations.length} violations; set SPA_CONTRACT_BURNDOWN=1 for a burn-down run that passes anyway`)
    exitCode ||= 1
  }
}
process.exit(exitCode)
