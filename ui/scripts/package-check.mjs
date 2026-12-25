// The packaged backroom crate carries exactly the UI build's distribution: `scripts/package-check`
// runs this with the `.crate` it packaged (or was given) and the build's `distribution.json`.
//
//   node ui/scripts/package-check.mjs --crate <file.crate> --expect <distribution.json> --scratch <dir> [--self-test]
//
// It extracts the crate with `tar` and runs `dist-check --crate` on it. `--self-test` then tampers
// with copies of the same crate (extract, change one thing, re-tar, extract again) and requires each
// to fail with exactly its codes, while the listing still holds the paths a crate must carry.
import { spawnSync } from 'node:child_process'
import { cpSync, mkdirSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { checkCrate, formatProblem } from './dist-check.mjs'
import { PACKAGED_PATHS, TAMPERINGS, codesOf, exactly } from './tamper.mjs'

const option = (name) => {
  const index = process.argv.indexOf(name)
  return index === -1 ? null : process.argv[index + 1]
}

function tar(args) {
  const result = spawnSync('tar', args, { encoding: 'utf8' })
  if (result.status !== 0) throw new Error(`tar ${args.join(' ')}: ${result.stderr}`)
  return result.stdout
}

/** Extracts `crate` into `dir` and returns the crate's top directory (`backroom-<version>`). */
function extract(crate, dir) {
  mkdirSync(dir, { recursive: true })
  tar(['-xzf', crate, '-C', dir])
  const tops = readdirSync(dir)
  if (tops.length !== 1) throw new Error(`${crate} doesn't hold one top directory: ${tops.join(', ')}`)
  return { top: tops[0], at: join(dir, tops[0]) }
}

/** The paths a crate must list that `crate` doesn't. */
function unlisted(crate, top) {
  const listed = new Set(tar(['-tzf', crate]).split('\n'))
  return PACKAGED_PATHS.filter((path) => !listed.has(`${top}/${path}`))
}

const crate = option('--crate')
const expect = option('--expect')
const scratch = option('--scratch')
if (!crate || !expect || !scratch) {
  console.error('usage: package-check.mjs --crate <file.crate> --expect <distribution.json> --scratch <dir> [--self-test]')
  process.exit(2)
}

// The reviewed third-party inventory the build held the notices to: the crate's must list exactly it.
const inventory = JSON.parse(readFileSync(new URL('../third-party.json', import.meta.url), 'utf8'))
const { top, at } = extract(crate, join(scratch, 'crate'))
const missing = unlisted(crate, top)
const problems = checkCrate(at, { expect, inventory })
for (const problem of problems) console.log(formatProblem(problem))
if (missing.length) console.log(`the crate doesn't list ${missing.join(', ')}`)
if (problems.length || missing.length) {
  console.error(`package-check: ${crate} isn't the distribution in ${expect}`)
  process.exit(1)
}
const files = JSON.parse(readFileSync(join(at, 'dist/distribution.json'), 'utf8')).files.length
console.log(`package-check: ${crate} carries the distribution (${files} files, ${readFileSync(expect).length} B manifest)`)

if (process.argv.includes('--self-test')) {
  const previousKit = readFileSync(new URL('../test/fixtures/kit/v1-previous/kit.js', import.meta.url))
  const failures = []
  TAMPERINGS.forEach((tampering, index) => {
    const work = join(scratch, `tampered-${index + 1}`)
    mkdirSync(work, { recursive: true })
    cpSync(at, join(work, top), { recursive: true })
    tampering.apply(join(work, top), { previousKit })
    const tampered = join(scratch, `tampered-${index + 1}.crate`)
    tar(['-czf', tampered, '-C', work, top])
    const gone = unlisted(tampered, top)
    const { at: again } = extract(tampered, join(scratch, `extracted-${index + 1}`))
    const found = checkCrate(again, { expect, inventory })
    if (gone.length) failures.push(`${index + 1} ${tampering.name}: the crate no longer lists ${gone.join(', ')}`)
    if (!exactly(found, tampering.codes)) {
      failures.push(`${index + 1} ${tampering.name}: expected [${tampering.codes.join(', ')}], got [${codesOf(found).join(', ')}]${found.length ? `\n      ${found.map(formatProblem).join('\n      ')}` : ''}`)
    }
  })
  if (failures.length) {
    console.error(`package-check self-test: ${failures.length} of ${TAMPERINGS.length} tamperings weren't caught as expected:\n  ${failures.join('\n  ')}`)
    process.exit(1)
  }
  console.log(`package-check self-test: each of ${TAMPERINGS.length} tamperings failed with exactly its codes`)
}
