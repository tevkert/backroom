#!/usr/bin/env node
// Checks a copy of backroom's browser distribution against its manifest (`distribution.json`).
// Node built-ins only (Node 22 or later), so it runs from any copy of the distribution.
//
//   node dist-check.mjs --dir <distribution> [--expect <distribution.json>]
//       the files under public/, authoring/ and embed/ are the manifest's, byte for byte, and the
//       third-party notices cover what the manifest and the files say they carry, with the license
//       texts the manifest recorded
//   node dist-check.mjs --crate <extracted .crate> [--expect <distribution.json>]
//       the same for a packaged backroom crate (dist/, dist-compressed/, src/http/shell/)
//   node dist-check.mjs --url <origin> --manifest <distribution.json>
//       a running server sends the manifest's files (HEAD requests: status, ETag, encoding, type,
//       caching) and nothing else under the prefix
//
// It prints one line per problem, `<code> <path>: <detail>`, and exits 1 if there is any. A check
// that reads a file's content runs only when the file matches the manifest, so one changed file
// gives one problem.

import { createHash } from 'node:crypto'
import { existsSync, lstatSync, readdirSync, readFileSync } from 'node:fs'
import { request as httpRequest } from 'node:http'
import { request as httpsRequest } from 'node:https'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { brotliDecompressSync, gunzipSync } from 'node:zlib'

export const FORMAT = 1
export const MANIFEST = 'distribution.json'
export const SCHEMA = 'distribution.schema.json'
/** The extensions a public file may have: what a browser fetches for the SPA. */
export const PUBLIC_EXTENSIONS = ['.js', '.css', '.woff2', '.woff', '.svg', '.png', '.webp', '.avif', '.gif', '.jpg', '.jpeg', '.ico', '.txt']
/** Where the crate keeps the embedding files whose source lives in it. */
export const CRATE_SOURCES = {
  'embed/theme.js': 'src/http/shell/theme.js',
  'embed/schema-prefetch.js': 'src/http/shell/schema-prefetch.js',
  'embed/shell.example.html': 'src/http/shell/example.html',
  'embed/lang/en.json': 'lang/panel/en.json',
}
const ROLE_DIRS = { public: 'public/', authoring: 'authoring/', embedding: 'embed/' }
const CODINGS = { br: '.br', gzip: '.gz' }

export const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')
export const idOf = (sha) => sha.slice(0, 16)
export const cspHashOf = (bytes) => `sha256-${createHash('sha256').update(bytes).digest('base64')}`

/** JSON with sorted keys and no whitespace. */
export function canonical(value) {
  if (Array.isArray(value)) return `[${value.map(canonical).join(',')}]`
  if (value && typeof value === 'object') {
    return `{${Object.keys(value).sort().map((key) => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}`
  }
  return JSON.stringify(value)
}

/** `sha256:` over the canonical manifest without its `digest`. */
export function digestOf(manifest) {
  const { digest: _, ...rest } = manifest
  return `sha256:${sha256(canonical(rest))}`
}

/** Where a manifest path sits in the crate, or `null` for a file the crate doesn't carry. */
export function cratePathOf(path) {
  if (path.startsWith('public/')) return `dist/${path.slice('public/'.length)}`
  if (path.startsWith('authoring/')) return `dist/${path.slice('authoring/'.length)}`
  return CRATE_SOURCES[path] ?? null
}

/** Where an encoding's manifest path sits in the crate. */
export const crateEncodingPathOf = (path) => `dist-compressed/${path.slice('public/'.length)}`

/** Whether backroom's routes can serve a public file: a plain name in `app/`, or the kit. */
export function servable(path) {
  if (path === 'public/kit/v1/kit.js') return true
  if (!path.startsWith('public/app/')) return false
  const name = path.slice('public/app/'.length)
  return name !== '' && !name.startsWith('.') && !/[/\\:]/.test(name)
}

const SEGMENT = /^[A-Za-z0-9_@+-][A-Za-z0-9._@+-]*$/
const safePath = (path) => typeof path === 'string' && path.split('/').every((segment) => SEGMENT.test(segment) && segment !== '..')
const isSha = (value) => typeof value === 'string' && /^[0-9a-f]{64}$/.test(value)
const isSize = (value) => Number.isInteger(value) && value >= 0

/** The manifest's shape, as far as the checks rely on it (the build validates the full schema). */
function shapeProblems(manifest) {
  const problems = []
  const fail = (detail) => problems.push(detail)
  if (!manifest || typeof manifest !== 'object' || Array.isArray(manifest)) return ['not a JSON object']
  if (manifest.format !== FORMAT) fail(`format ${JSON.stringify(manifest.format)}, not ${FORMAT}`)
  if (typeof manifest.assetPrefix !== 'string' || !manifest.assetPrefix.startsWith('/') || manifest.assetPrefix.endsWith('/')) fail('assetPrefix is not a path')
  if (!manifest.protocol || typeof manifest.protocol !== 'object') fail('no protocol')
  if (!manifest.entries || typeof manifest.entries !== 'object') fail('no entries')
  if (!Array.isArray(manifest.files)) return [...problems, 'files is not a list']
  let previous = ''
  for (const file of manifest.files) {
    const where = file?.path ?? JSON.stringify(file)
    const dir = ROLE_DIRS[file?.role]
    if (!dir) { fail(`${where}: unknown role ${JSON.stringify(file?.role)}`); continue }
    if (!safePath(file.path) || !file.path.startsWith(dir)) fail(`${where}: not a plain path under ${dir}`)
    if (file.path <= previous) fail(`${where}: files are not sorted by path, or listed twice`)
    previous = file.path
    if (!isSize(file.size) || !isSha(file.sha256) || file.id !== idOf(file.sha256 ?? '')) fail(`${where}: size, sha256 or id is malformed`)
    if (file.role !== 'public') continue
    if (!Array.isArray(file.encodings)) { fail(`${where}: no encodings`); continue }
    for (const encoding of file.encodings) {
      const suffix = CODINGS[encoding?.coding]
      if (!suffix || encoding.path !== `${file.path}${suffix}`) fail(`${where}: an encoding isn't the file's .br or .gz sibling`)
      else if (!isSize(encoding.size) || !isSha(encoding.sha256) || encoding.id !== idOf(encoding.sha256 ?? '')) fail(`${encoding.path}: size, sha256 or id is malformed`)
    }
  }
  return problems
}

/** Parses manifest text: `{ manifest }`, or `{ problems }` with `manifest.parse` lines. */
export function parseManifest(text, where = MANIFEST) {
  let manifest
  try {
    manifest = JSON.parse(text)
  } catch (error) {
    return { problems: [{ code: 'manifest.parse', path: where, detail: `not JSON (${error.message})` }] }
  }
  const shape = shapeProblems(manifest)
  if (shape.length) return { problems: shape.map((detail) => ({ code: 'manifest.parse', path: where, detail })) }
  return { manifest }
}

const readIfFile = (path) => {
  try {
    return lstatSync(path).isFile() ? readFileSync(path) : null
  } catch {
    return null
  }
}

/** Every file under `root` (links included, never followed), relative to it with `/`. */
function walk(root, prefix = '') {
  if (!existsSync(root)) return []
  const out = []
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name
    if (entry.isDirectory()) out.push(...walk(join(root, entry.name), rel))
    else out.push(rel)
  }
  return out
}

/**
 * The relative modules a built module imports: `static` (`import"./x.js"`, `…from"./x.js"`, which
 * load with it) and `dynamic` (`import("./x.js")`, loaded on demand), each sorted, without `./`.
 * A dynamic import's name may be quoted either way or written as a template literal without
 * substitutions (``import(`./x.js`)``, as the bundler writes it); one built from a `${…}` names no
 * single file and isn't listed.
 */
export function moduleImports(text) {
  const named = (pattern) => [...new Set([...text.matchAll(pattern)].map((match) => match[2]))].sort()
  return {
    static: named(/(?:\bfrom\s*|\bimport\s*)(["'])\.\/([^"'/]+)\1/g),
    dynamic: named(/\bimport\s*\(\s*(["'`])\.\/((?:(?!\$\{)[^"'`/\\])+)\1\s*\)/g),
  }
}

/** The third-party notices' file name, beside `app.js`. */
export const NOTICES_NAME = 'THIRD-PARTY-NOTICES.txt'
const NOTICE_RULE = '='.repeat(80)

/** The browser distribution's notices preamble. */
export const NOTICES_PREAMBLE = [
  "Third-party notices for backroom's browser distribution",
  '',
  'backroom is MIT-licensed (see its LICENSE file). Its browser distribution includes the',
  'components below, in its scripts, its stylesheet and its fonts. Each heading names a component,',
  'its version and its license, and the license text follows it.',
]

/**
 * The notices file for `components` (`{ name, version, license, text }`): the `preamble` lines,
 * then one section per component, sorted by name, each a heading `<name> <version> (<license>)`
 * between two rules and then its license text.
 */
export function formatNotices(components, preamble = NOTICES_PREAMBLE) {
  const sorted = [...components].sort((a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : a.name.toLowerCase() > b.name.toLowerCase() ? 1 : 0))
  return `${preamble.join('\n')}\n${sorted.map((component) => `\n${NOTICE_RULE}\n${component.name} ${component.version} (${component.license})\n${NOTICE_RULE}\n\n${component.text.trim()}\n`).join('')}`
}

/** The sections of a notices file: `{ sections: [{ name, version, license, text }], malformed }`. */
export function parseNotices(text) {
  const headings = [...text.matchAll(new RegExp(`^${NOTICE_RULE}\\n(.*)\\n${NOTICE_RULE}$`, 'gm'))]
  const sections = []
  const malformed = []
  headings.forEach((match, i) => {
    const body = text.slice(match.index + match[0].length, headings[i + 1]?.index ?? text.length).trim()
    const heading = match[1].match(/^(\S+) (\S+) \((.+)\)$/)
    if (heading) sections.push({ name: heading[1], version: heading[2], license: heading[3], text: body })
    else malformed.push(match[1])
  })
  return { sections, malformed }
}

/** The packages a file's legal banners name (`/*! tailwindcss v4.3.5 | MIT License ...`). */
export function bannersOf(text) {
  return [...text.matchAll(/\/\*!\s*([@a-z0-9][\w./@-]*) v(\d[\w.+-]*)\s*\|/g)].map((match) => ({ name: match[1], version: match[2] }))
}

/** A chunk name `<name>-<hash>.js` under `public/app/`: the only files cached `immutable`. */
export const CHUNK = /^public\/app\/[A-Za-z0-9_][A-Za-z0-9_.-]*-[A-Za-z0-9_-]{8}\.js$/

/** The value exports of a built module: its final `export{…}` clause. */
export function moduleExports(text) {
  const clause = text.trimEnd().match(/export\s*\{([^}]*)\}\s*;?$/)
  if (!clause) return []
  return clause[1].split(',').map((item) => item.trim()).filter(Boolean).map((item) => item.split(/\s+as\s+/).pop().trim()).sort()
}

/** The value exports a declaration file promises (types and interfaces excluded, overloads once). */
export function declaredExports(text) {
  const names = new Set()
  for (const [, name] of text.matchAll(/^export\s+declare\s+(?:abstract\s+)?(?:function|const|let|var|class|enum)\s+([A-Za-z_$][\w$]*)/gm)) names.add(name)
  for (const [, list] of text.matchAll(/^export\s*\{([^}]*)\}/gm)) {
    for (const item of list.split(',')) {
      const trimmed = item.trim()
      if (trimmed && !trimmed.startsWith('type ')) names.add(trimmed.split(/\s+as\s+/).pop().trim())
    }
  }
  return [...names].sort()
}

const sameList = (a, b) => a.length === b.length && a.every((value, i) => value === b[i])

/**
 * The checks shared by every on-disk mode. `layout` maps manifest paths to files on disk:
 * `file(path)` and `encoding(path)` give an absolute path (or `null` when this copy doesn't carry
 * the file), and `unexpected(listed)` lists the files on disk the manifest doesn't account for.
 */
function checkLayout(manifestText, layout, { expectText = null, protocol = false, inventory = null } = {}) {
  const parsed = parseManifest(manifestText, layout.manifestPath)
  if (parsed.problems) return parsed.problems
  const manifest = parsed.manifest
  const problems = []
  const report = (code, path, detail) => problems.push({ code, path, detail })

  if (manifest.digest !== digestOf(manifest)) report('manifest.digest', layout.manifestPath, `digest ${manifest.digest} isn't ${digestOf(manifest)}`)
  if (expectText !== null && !Buffer.from(manifestText).equals(Buffer.from(expectText))) report('manifest.expect', layout.manifestPath, "isn't the expected manifest")

  // Each file and encoding against its record. Only a matching file is read for anything else.
  const ok = new Map()
  const listed = new Map(manifest.files.map((file) => [file.path, file]))
  for (const file of manifest.files) {
    const location = layout.file(file.path)
    if (location === null) continue
    const bytes = readIfFile(location)
    if (!bytes) { report('file.missing', file.path, `not found at ${location}`); continue }
    if (bytes.length !== file.size || sha256(bytes) !== file.sha256) { report('file.changed', file.path, `${bytes.length} bytes, sha256 ${sha256(bytes)}; the manifest has ${file.size} bytes, ${file.sha256}`); continue }
    ok.set(file.path, bytes)
  }
  for (const file of manifest.files) {
    if (file.role !== 'public') continue
    // Every script and stylesheet ships precompressed: served without its siblings, it would go
    // out several times larger with nothing to say so.
    if (file.path.endsWith('.js') || file.path.endsWith('.css')) {
      for (const [coding, suffix] of Object.entries(CODINGS)) {
        if (!file.encodings.some((encoding) => encoding.coding === coding)) report('encoding.missing', `${file.path}${suffix}`, `the manifest lists no ${coding} representation of ${file.path}`)
      }
    }
    for (const encoding of file.encodings) {
      const location = layout.encoding(encoding.path)
      const bytes = readIfFile(location)
      if (!bytes) { report('encoding.missing', encoding.path, `not found at ${location}`); continue }
      if (bytes.length !== encoding.size || sha256(bytes) !== encoding.sha256) { report('encoding.changed', encoding.path, `${bytes.length} bytes, sha256 ${sha256(bytes)}; the manifest has ${encoding.size} bytes, ${encoding.sha256}`); continue }
      if (!ok.has(file.path)) continue
      let decoded
      try {
        decoded = encoding.coding === 'br' ? brotliDecompressSync(bytes) : gunzipSync(bytes)
      } catch (error) {
        report('encoding.decode', encoding.path, `doesn't decode (${error.message})`)
        continue
      }
      if (sha256(decoded) !== file.sha256) report('encoding.decode', encoding.path, `decodes to sha256 ${sha256(decoded)}, not the file's ${file.sha256}`)
    }
  }

  const accounted = new Set()
  for (const file of manifest.files) {
    const location = layout.file(file.path)
    if (location !== null) accounted.add(location)
    if (file.role === 'public') for (const encoding of file.encodings) accounted.add(layout.encoding(encoding.path))
  }
  for (const path of layout.unexpected(accounted)) report('file.unexpected', path, "the manifest doesn't list it")

  // Where the public files are served, and where the crate keeps them.
  const prefix = manifest.assetPrefix
  const cratePaths = new Map([['dist/distribution.json', MANIFEST]])
  for (const file of manifest.files) {
    if (file.role === 'public') {
      const url = `${prefix}/${file.path.slice('public/'.length)}`
      if (file.url !== url || !servable(file.path)) report('path.unservable', file.path, `backroom serves only ${prefix}/app/<name> and ${prefix}/kit/v1/kit.js (its url is ${file.url})`)
      if (!PUBLIC_EXTENSIONS.some((extension) => file.path.endsWith(extension))) report('path.extension', file.path, `a public file is one of ${PUBLIC_EXTENSIONS.join(' ')}`)
      if (file.cache === 'immutable' && !CHUNK.test(file.path)) report('path.immutable', file.path, 'only a chunk named by its content hash (public/app/<name>-<hash>.js) is cached immutable whatever its query')
    }
    if (file.role === 'embedding') continue
    const cratePath = cratePathOf(file.path)
    if (cratePaths.has(cratePath)) report('path.collision', file.path, `lands on ${cratePath} like ${cratePaths.get(cratePath)}`)
    else cratePaths.set(cratePath, file.path)
  }

  // References: to a file the manifest doesn't list, or with another file's id. A listed file that
  // is missing on disk has said so already.
  const publicByUrl = new Map(manifest.files.filter((file) => file.role === 'public').map((file) => [file.url, file]))
  // A stylesheet's and the shell's links to a versioned file carry its id, or a browser would
  // cache the file under a URL that never changes; a script's literal may name the plain URL.
  const reference = (from, target, { placeholders = false, versioned = false } = {}) => {
    const [path, query = ''] = target.split('?')
    const file = publicByUrl.get(path)
    if (!file) { report('ref.unresolved', from, `${target} names no public file`); return null }
    const id = new URLSearchParams(query).get('id')
    if (id === null) {
      if (versioned && file.cache === 'versioned') report('ref.id', from, `${target}: a link to a versioned file needs its ?id=`)
      return file
    }
    const expected = placeholders ? `{{${file.path.split('/').pop()}}}` : file.id
    if (id !== expected) report('ref.id', from, `${target}: the id isn't ${expected}`)
    return file
  }
  const entries = manifest.entries
  const entryRoles = [
    ['script', [entries.script], 'public'], ['preload', entries.preload ?? [], 'public'], ['stylesheet', [entries.stylesheet], 'public'], ['fonts', (entries.fonts ?? []).map((font) => font.path), 'public'], ['kit', [entries.kit], 'public'],
    ['harness', [entries.harness], 'authoring'], ['declarations', entries.declarations ?? [], 'authoring'],
    ['snippets', Object.values(entries.snippets ?? {}), 'embedding'], ['catalog', [entries.catalog], 'embedding'], ['checker', [entries.checker], 'embedding'],
    ['notices', entries.notices ? [entries.notices.path] : [], 'public'],
  ]
  for (const [key, paths, role] of entryRoles) {
    for (const path of paths) if (listed.get(path)?.role !== role) report('ref.unresolved', `entries.${key}`, `${path} isn't a listed ${role} file`)
  }
  const escaped = prefix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const literals = new RegExp(`(["'\`])(${escaped}/[^"'\`\\s]*)\\1`, 'g')
  const kitUrl = listed.get(entries.kit)?.url
  for (const [path, bytes] of ok) {
    const text = bytes.toString('utf8')
    const file = listed.get(path)
    if (file.role === 'public' && path.endsWith('.css')) {
      for (const [, raw] of text.matchAll(/url\(\s*([^)]*?)\s*\)/g)) {
        const target = raw.replace(/^(["'])(.*)\1$/, '$2')
        if (target.startsWith('data:') || target.startsWith('#')) continue
        if (!target.startsWith(`${prefix}/`)) { report('ref.prefix', path, `url(${target}) isn't under ${prefix}/`); continue }
        reference(path, target, { versioned: true })
      }
    }
    if (path.endsWith('.js') && (file.role === 'public' || path === entries.harness)) {
      // A directory (`${prefix}/app/`, the base a chunk loader joins names to) names no file.
      const named = [...text.matchAll(literals)].map((match) => match[2])
      for (const target of named) if (!target.endsWith('/')) reference(path, target)
      if (path === entries.harness && !named.includes(kitUrl)) report('ref.unresolved', path, `doesn't map the kit's URL ${kitUrl}`)
    }
    // A chunk a module imports by a relative name is served beside it, under that name.
    if (file.role === 'public' && path.endsWith('.js')) {
      const dir = path.slice(0, path.lastIndexOf('/') + 1)
      const imports = moduleImports(text)
      for (const name of [...imports.static, ...imports.dynamic]) {
        const target = listed.get(`${dir}${name}`)
        if (target?.role !== 'public') report('ref.unresolved', path, `imports ./${name}, which names no public file`)
        else if (target.cache !== 'immutable') report('ref.id', path, `imports ./${name} by a name without its ?id=, so it must be a content-hashed chunk cached immutable`)
      }
    }
    if (path === entries.snippets?.shellExample) {
      const named = [...text.matchAll(/\s(?:href|src)="([^"]*)"/g)].map((match) => match[1]).filter((target) => target.startsWith(`${prefix}/`))
      const resolved = named.map((target) => reference(path, target, { placeholders: true, versioned: true })?.path)
      for (const entry of [entries.script, entries.stylesheet]) if (!resolved.includes(entry)) report('ref.unresolved', path, `doesn't link ${entry}`)
    }
    if (file.cspHash !== undefined && file.cspHash !== cspHashOf(bytes)) report('snippet.csp', path, `cspHash ${file.cspHash} isn't ${cspHashOf(bytes)}`)
  }

  // The third-party notices: a section for every component the manifest lists and nothing else, and
  // a listed component for what the files themselves show they carry (a legal banner, a font).
  const components = Array.isArray(entries.notices?.components) ? entries.notices.components : null
  if (!components) report('notice.missing', 'entries.notices', 'the manifest lists no third-party notices')
  else {
    const label = (component) => `${component.name} ${component.version} (${component.license})`
    if (ok.has(entries.notices.path)) {
      const { sections, malformed } = parseNotices(ok.get(entries.notices.path).toString('utf8'))
      for (const heading of malformed) report('notice.unlisted', entries.notices.path, `a section heading isn't "<name> <version> (<license>)": ${heading}`)
      for (const component of components) {
        const section = sections.find((entry) => label(entry) === label(component))
        if (!section) report('notice.missing', entries.notices.path, `no notice for ${label(component)}`)
        else if (!section.text) report('notice.missing', entries.notices.path, `the notice for ${label(component)} has no license text`)
        else if (sha256(section.text) !== component.sha256) report('notice.changed', entries.notices.path, `the license text for ${label(component)} has sha256 ${sha256(section.text)}; the manifest recorded ${component.sha256}`)
      }
      for (const section of sections) if (!components.some((component) => label(component) === label(section))) report('notice.unlisted', entries.notices.path, `a notice for ${label(section)}, which the manifest doesn't list`)
    }
    for (const [path, bytes] of ok) {
      const file = listed.get(path)
      if (file.role !== 'public' || !(path.endsWith('.css') || path.endsWith('.js'))) continue
      for (const banner of bannersOf(bytes.toString('utf8'))) {
        if (!components.some((component) => component.name === banner.name && component.version === banner.version)) report('notice.missing', path, `carries ${banner.name} ${banner.version}, which the notices don't list`)
      }
    }
    // With the reviewed inventory (the build's `ui/third-party.json`): the manifest lists exactly
    // its components, with the license texts it reviewed.
    if (inventory) {
      const reviewed = (component) => `${label(component)} sha256 ${component.sha256}`
      for (const component of components) if (!inventory.components.some((listed) => reviewed(listed) === reviewed(component))) report('notice.inventory', 'entries.notices', `${reviewed(component)} isn't in the inventory as it is`)
      for (const listed of inventory.components) if (!components.some((component) => reviewed(listed) === reviewed(component))) report('notice.inventory', 'entries.notices', `the inventory's ${reviewed(listed)} isn't listed`)
    }
    if ((entries.fonts ?? []).length && !components.some((component) => component.license === 'OFL-1.1')) report('notice.missing', 'entries.fonts', 'the fonts ship without a notice under the SIL Open Font License (OFL-1.1)')
  }

  // `entries.preload` is what the script loads up front: its static imports, and theirs.
  if (ok.has(entries.script)) {
    const dir = entries.script.slice(0, entries.script.lastIndexOf('/') + 1)
    const closure = new Set()
    const pending = [entries.script]
    while (pending.length) {
      const at = pending.pop()
      if (!ok.has(at)) continue
      for (const name of moduleImports(ok.get(at).toString('utf8')).static) {
        const target = `${dir}${name}`
        if (closure.has(target)) continue
        closure.add(target)
        pending.push(target)
      }
    }
    const want = [...closure].sort()
    const have = [...(entries.preload ?? [])].sort()
    if (!sameList(want, have)) report('ref.preload', 'entries.preload', `lists ${have.join(', ') || 'nothing'}; ${entries.script} loads ${want.join(', ') || 'nothing'} up front`)
  }

  if (protocol) {
    const abi = manifest.protocol.kitAbi
    // The ABI is read from the declarations only when all of them match their record: a missing
    // or changed one has said so already.
    const declarationsOk = (entries.declarations ?? []).every((path) => ok.has(path))
    const literalsFound = (entries.declarations ?? []).flatMap((path) => (ok.has(path) ? [...ok.get(path).toString('utf8').matchAll(/readonly\s+abi:\s*(\d+)/g)].map((match) => Number(match[1])) : []))
    if (declarationsOk && (!literalsFound.length || literalsFound.some((value) => value !== abi))) report('protocol.abi', 'protocol.kitAbi', `${abi}, but the declarations say ${literalsFound.join(', ') || 'nothing'}`)
    const modules = manifest.protocol.modules ?? {}
    for (const path of [entries.kit, entries.harness]) if (!(path in modules)) report('protocol.exports', path, 'protocol.modules has no entry for it')
    for (const [path, exports] of Object.entries(modules)) {
      const sorted = [...exports].sort()
      if (ok.has(path) && !sameList(sorted, moduleExports(ok.get(path).toString('utf8')))) report('protocol.exports', path, `the module exports ${moduleExports(ok.get(path).toString('utf8')).join(', ')}; the manifest lists ${sorted.join(', ')}`)
      const declarations = `authoring/${path.replace(/^(public|authoring)\//, '').replace(/\.js$/, '.d.ts')}`
      if (!listed.has(declarations)) { report('protocol.exports', path, `no declarations at ${declarations}`); continue }
      if (ok.has(declarations) && !sameList(sorted, declaredExports(ok.get(declarations).toString('utf8')))) report('protocol.exports', path, `the declarations export ${declaredExports(ok.get(declarations).toString('utf8')).join(', ')}; the manifest lists ${sorted.join(', ')}`)
    }
  }
  return problems
}

/** Checks a distribution directory (`ui/dist/` or a copy of it). */
export function checkDir(dir, { expect = null, protocol = true, inventory = null } = {}) {
  const manifestPath = join(dir, MANIFEST)
  const text = readIfFile(manifestPath)
  if (!text) return [{ code: 'manifest.parse', path: MANIFEST, detail: `not found in ${dir}` }]
  const layout = {
    manifestPath: MANIFEST,
    file: (path) => join(dir, path),
    encoding: (path) => join(dir, path),
    // Everything in the directory, its top level included, except the manifest and its schema.
    unexpected: (accounted) => walk(dir).filter((rel) => rel !== MANIFEST && rel !== SCHEMA && !rel.endsWith('/.gitkeep') && rel !== '.gitkeep' && !accounted.has(join(dir, rel))),
  }
  return checkLayout(text.toString('utf8'), layout, { expectText: expect === null ? null : readFileSync(expect, 'utf8'), protocol, inventory })
}

/** Checks an extracted backroom crate against its own manifest and, with `expect`, the build's. */
export function checkCrate(dir, { expect = null, inventory = null } = {}) {
  const manifestPath = join(dir, 'dist', MANIFEST)
  const text = readIfFile(manifestPath)
  if (!text) return [{ code: 'manifest.parse', path: `dist/${MANIFEST}`, detail: `not found in ${dir}` }]
  const layout = {
    manifestPath: `dist/${MANIFEST}`,
    file: (path) => {
      const at = cratePathOf(path)
      return at === null ? null : join(dir, at)
    },
    encoding: (path) => join(dir, crateEncodingPathOf(path)),
    unexpected: (accounted) => ['dist', 'dist-compressed'].flatMap((top) => walk(join(dir, top), top)).filter((rel) => !rel.endsWith('/.gitkeep') && rel !== `dist/${MANIFEST}` && !accounted.has(join(dir, rel))),
  }
  return checkLayout(text.toString('utf8'), layout, { expectText: expect === null ? null : readFileSync(expect, 'utf8'), inventory })
}

const IMMUTABLE = 'public, max-age=31536000, immutable'

/** One `HEAD` request: `{ status, headers }`. */
function head(url, headers) {
  return new Promise((resolve, reject) => {
    const request = (url.protocol === 'https:' ? httpsRequest : httpRequest)(url, { method: 'HEAD', headers }, (response) => {
      response.resume()
      resolve({ status: response.statusCode, headers: response.headers })
    })
    request.on('error', reject)
    request.setTimeout(10_000, () => request.destroy(new Error('timed out')))
    request.end()
  })
}

/** Checks what a running server at `origin` sends against the manifest at `manifestPath`. */
export async function checkUrl(origin, manifestPath) {
  const parsed = parseManifest(readFileSync(manifestPath, 'utf8'), manifestPath)
  if (parsed.problems) return parsed.problems
  const manifest = parsed.manifest
  const problems = []
  const report = (code, path, detail) => problems.push({ code, path, detail })
  const at = (path) => new URL(path, origin)
  const probe = async (path, encoding) => {
    try {
      return await head(at(path), { 'accept-encoding': encoding })
    } catch (error) {
      report('http.status', path, `request failed: ${error.message}`)
      return null
    }
  }
  for (const file of manifest.files.filter((entry) => entry.role === 'public')) {
    const plain = file.cache === 'versioned' ? 'no-cache' : file.cache === 'immutable' ? IMMUTABLE : 'public, no-cache'
    const representations = [{ coding: 'identity', id: file.id, url: file.url }, ...file.encodings.map((encoding) => ({ coding: encoding.coding, id: encoding.id, url: file.url }))]
    for (const representation of representations) {
      const response = await probe(representation.url, representation.coding)
      if (!response) continue
      const where = `${file.url} (${representation.coding})`
      if (response.status !== 200) { report('http.status', where, `${response.status}, not 200`); continue }
      if (response.headers.etag !== `"${representation.id}"`) report('http.etag', where, `ETag ${response.headers.etag}, not "${representation.id}"`)
      const coding = response.headers['content-encoding'] ?? 'identity'
      if (coding !== representation.coding) report('http.encoding', where, `Content-Encoding ${coding}, not ${representation.coding}`)
      if (response.headers['content-type'] !== file.contentType) report('http.type', where, `Content-Type ${response.headers['content-type']}, not ${file.contentType}`)
      if (response.headers['cache-control'] !== plain) report('http.cache', where, `Cache-Control ${response.headers['cache-control']}, not ${plain}`)
      const vary = (response.headers.vary ?? '').split(',').map((name) => name.trim().toLowerCase())
      if (file.encodings.length && !vary.includes('accept-encoding')) report('http.vary', where, `Vary ${response.headers.vary ?? '(none)'}, not Accept-Encoding`)
      if (file.cache === 'revalidate' && response.headers['x-content-type-options'] !== 'nosniff') report('http.nosniff', where, 'no X-Content-Type-Options: nosniff')
    }
    const versioned = await probe(`${file.url}?id=${file.id}`, 'identity')
    const expected = file.cache === 'revalidate' ? 'public, no-cache' : IMMUTABLE
    if (versioned && versioned.status === 200 && versioned.headers['cache-control'] !== expected) report('http.cache', `${file.url}?id=${file.id}`, `Cache-Control ${versioned.headers['cache-control']}, not ${expected}`)
    else if (versioned && versioned.status !== 200) report('http.status', `${file.url}?id=${file.id}`, `${versioned.status}, not 200`)
  }
  // Nothing else under the prefix: not the authoring files, the manifest, a sibling as a URL, an
  // unknown path or the prefix's own directory.
  const prefix = manifest.assetPrefix
  const hidden = [
    ...manifest.files.filter((file) => file.role === 'authoring').map((file) => `${prefix}/${file.path.slice('authoring/'.length)}`),
    ...manifest.files.filter((file) => file.role === 'public').flatMap((file) => file.encodings.map((encoding) => `${prefix}/${encoding.path.slice('public/'.length)}`)),
    `${prefix}/${MANIFEST}`, `${prefix}/index.html`, `${prefix}/unknown`, prefix, `${prefix}/`,
  ]
  for (const path of hidden) {
    const response = await probe(path, 'identity')
    if (response && response.status !== 404) report('http.status', path, `${response.status}, not 404`)
  }
  return problems
}

export const formatProblem = ({ code, path, detail }) => `${code} ${path}: ${detail}`

const USAGE = 'usage: dist-check.mjs --dir <distribution> [--expect <distribution.json>] | --crate <extracted crate> [--expect <distribution.json>] | --url <origin> --manifest <distribution.json>'

async function main(argv) {
  // Every option takes a value: one given without it (`--expect` last) would quietly skip what it
  // asks for, so it is a usage error, as an argument the checker doesn't know is.
  const options = {}
  for (let i = 0; i < argv.length; i += 2) {
    const [name, value] = [argv[i], argv[i + 1]]
    if (!['--dir', '--crate', '--expect', '--url', '--manifest'].includes(name) || name in options || value === undefined || value.startsWith('--')) {
      console.error(`dist-check: ${name in options ? `${name} given twice` : value === undefined || value?.startsWith('--') ? `${name} needs a value` : `unknown argument ${name}`}\n${USAGE}`)
      return 2
    }
    options[name] = value
  }
  const modes = ['--dir', '--crate', '--url'].filter((name) => name in options)
  const option = (name) => options[name] ?? null
  let problems
  if (modes.length !== 1 || ('--expect' in options && modes[0] === '--url') || (modes[0] === '--url') !== ('--manifest' in options)) {
    console.error(USAGE)
    return 2
  }
  if (modes[0] === '--dir') problems = checkDir(option('--dir'), { expect: option('--expect') })
  else if (modes[0] === '--crate') problems = checkCrate(option('--crate'), { expect: option('--expect') })
  else problems = await checkUrl(option('--url'), option('--manifest'))
  for (const problem of problems) console.log(formatProblem(problem))
  if (problems.length) {
    console.error(`dist-check: ${problems.length} problem${problems.length === 1 ? '' : 's'}`)
    return 1
  }
  console.log('dist-check: ok')
  return 0
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exit(await main(process.argv.slice(2)))
