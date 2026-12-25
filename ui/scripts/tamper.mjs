// The ways a packaged crate can differ from its build, each with the complete set of problem codes
// `dist-check --crate` must report for it. `scripts/package-check --self-test` applies them to the
// real `.crate`, and `dist.mjs --self-test` to a synthetic one.
import { readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { brotliCompressSync } from 'node:zlib'
import { NOTICES_NAME, digestOf, formatNotices, idOf, parseNotices, sha256 } from './dist-check.mjs'

/** The paths a packaged crate must list, whatever else it holds. */
export const PACKAGED_PATHS = ['dist/app/app.js', 'dist-compressed/app/app.js.br', 'dist/kit/v1/kit.js', 'dist-compressed/kit/v1/kit.js.br']

/**
 * Rewrites the notices file at `file` and records the new file in the manifest at `manifestPath`,
 * digest included, so the copy agrees with itself. `name`'s section is cut, or with `text` its
 * license text replaced. With `unlist` the manifest stops listing the component too, and with
 * `rehash` it records the replaced text's SHA-256.
 */
export function rewriteNotice({ file, manifestPath, name, text = null, unlist = false, rehash = false }) {
  const sections = parseNotices(readFileSync(file, 'utf8')).sections
  const kept = text === null ? sections.filter((section) => section.name !== name) : sections.map((section) => (section.name === name ? { ...section, text } : section))
  const written = formatNotices(kept)
  writeFileSync(file, written)
  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'))
  const record = manifest.files.find((entry) => entry.path === manifest.entries.notices.path)
  const hash = sha256(Buffer.from(written))
  Object.assign(record, { size: Buffer.byteLength(written), sha256: hash, id: idOf(hash) })
  if (unlist) manifest.entries.notices.components = manifest.entries.notices.components.filter((component) => component.name !== name)
  if (rehash) for (const component of manifest.entries.notices.components) if (component.name === name) component.sha256 = sha256(Buffer.from(text.trim()))
  manifest.digest = digestOf(manifest)
  writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`)
}

/**
 * Each tampering changes one thing in an extracted crate at `dir`. `context.previousKit` is a kit
 * of an earlier build.
 */
export const TAMPERINGS = [
  {
    name: 'the kit replaced by the previous one, its siblings left in place',
    apply: (dir, { previousKit }) => writeFileSync(join(dir, 'dist/kit/v1/kit.js'), previousKit),
    codes: ['file.changed'],
  },
  {
    name: 'a font removed',
    apply: (dir) => rmSync(join(dir, 'dist/app/inter-cyrillic.woff2')),
    codes: ['file.missing'],
  },
  {
    name: 'an unexpected file in dist/',
    apply: (dir) => writeFileSync(join(dir, 'dist/kit/v1/extra.js'), 'export const extra = 1\n'),
    codes: ['file.unexpected'],
  },
  {
    name: 'a stale sibling in dist-compressed/',
    apply: (dir) => writeFileSync(join(dir, 'dist-compressed/app/old.js.br'), brotliCompressSync(Buffer.from('old'))),
    codes: ['file.unexpected'],
  },
  {
    name: "app.css's Brotli sibling replaced by a valid stream of other bytes",
    apply: (dir) => writeFileSync(join(dir, 'dist-compressed/app/app.css.br'), brotliCompressSync(Buffer.from('body{color:red}'))),
    codes: ['encoding.changed'],
  },
  {
    name: "a chunk's Brotli sibling removed",
    apply: (dir) => {
      const manifest = JSON.parse(readFileSync(join(dir, 'dist/distribution.json'), 'utf8'))
      const chunk = manifest.files.find((file) => file.role === 'public' && file.cache === 'immutable')
      rmSync(join(dir, `dist-compressed/${chunk.path.slice('public/'.length)}.br`))
    },
    codes: ['encoding.missing'],
  },
  {
    // The core imports the charts on demand (``import(`./ChartView-….js`)``): with the chunk and its
    // record gone, that import names nothing the distribution serves.
    name: 'the chunk the core loads charts from removed, with its record',
    apply: (dir) => {
      const path = join(dir, 'dist/distribution.json')
      const manifest = JSON.parse(readFileSync(path, 'utf8'))
      const chunk = manifest.files.find((file) => /^public\/app\/ChartView-[^/]*\.js$/.test(file.path))
      manifest.files = manifest.files.filter((file) => file !== chunk)
      manifest.digest = digestOf(manifest)
      writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`)
      rmSync(join(dir, `dist/${chunk.path.slice('public/'.length)}`))
      for (const encoding of chunk.encodings ?? []) rmSync(join(dir, `dist-compressed/${encoding.path.slice('public/'.length)}`))
    },
    codes: ['manifest.expect', 'ref.unresolved'],
  },
  {
    name: 'the third-party notices removed',
    apply: (dir) => rmSync(join(dir, `dist/app/${NOTICES_NAME}`)),
    codes: ['file.missing'],
  },
  {
    // A copy that agrees with itself: only the build's manifest and the notices' own check see it.
    name: "React's notice cut, the notices re-recorded in the manifest",
    apply: (dir) => rewriteNotice({ file: join(dir, `dist/app/${NOTICES_NAME}`), manifestPath: join(dir, 'dist/distribution.json'), name: 'react' }),
    codes: ['manifest.expect', 'notice.missing'],
  },
  {
    name: "React's license text cut to its first words, the notices re-recorded in the manifest",
    apply: (dir) => rewriteNotice({ file: join(dir, `dist/app/${NOTICES_NAME}`), manifestPath: join(dir, 'dist/distribution.json'), name: 'react', text: 'MIT License' }),
    codes: ['manifest.expect', 'notice.changed'],
  },
  {
    // The manifest agrees with the file: the reviewed inventory still lists Scheduler.
    name: "Scheduler's notice cut and unlisted, the notices re-recorded in the manifest",
    apply: (dir) => rewriteNotice({ file: join(dir, `dist/app/${NOTICES_NAME}`), manifestPath: join(dir, 'dist/distribution.json'), name: 'scheduler', unlist: true }),
    codes: ['manifest.expect', 'notice.inventory'],
  },
  {
    name: 'one byte of the theme snippet changed',
    apply: (dir) => {
      const path = join(dir, 'src/http/shell/theme.js')
      const bytes = readFileSync(path)
      bytes[0] ^= 1
      writeFileSync(path, bytes)
    },
    codes: ['file.changed'],
  },
  {
    name: 'the manifest replaced by a self-consistent one of another build',
    apply: (dir) => {
      const path = join(dir, 'dist/distribution.json')
      const manifest = JSON.parse(readFileSync(path, 'utf8'))
      manifest.version = `${manifest.version}-other`
      manifest.digest = digestOf(manifest)
      writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`)
    },
    codes: ['manifest.expect'],
  },
]

/** The sorted codes of `problems`, one per problem. */
export const codesOf = (problems) => problems.map((problem) => problem.code).sort()

/** Whether `problems` are exactly `codes` (one problem per code). */
export const exactly = (problems, codes) => {
  const got = codesOf(problems)
  const want = [...codes].sort()
  return got.length === want.length && got.every((code, i) => code === want[i])
}
