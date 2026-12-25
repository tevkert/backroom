// Assembles backroom's browser distribution, `ui/dist/`, from the staged build, writes its manifest
// (`distribution.json`), validates it against `ui/distribution.schema.json` (generated from the Rust
// type), checks it with `dist-check.mjs`, and only then syncs the crate's projection
// (`crates/backroom/dist/` and `dist-compressed/`).
//
//   node scripts/dist.mjs               # after `vite build` and `node scripts/kit.mjs` (npm run build)
//   node scripts/dist.mjs --self-test   # the checks and the sync against synthetic distributions
import { cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmdirSync, rmSync, statSync, unlinkSync, utimesSync, writeFileSync, symlinkSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, sep } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { brotliCompressSync, constants as zlib, gzipSync } from 'node:zlib'
import { BUILD_FILES, DISCOVERED, NOTICE_PATHS, buildPin, notices, publicFiles, readInventory, readRecords, stagedUnder } from './notices.mjs'
import { assetPrefix } from './prefix.mjs'
import { CHUNK, MANIFEST, NOTICES_NAME, SCHEMA, checkCrate, checkDir, checkUrl, crateEncodingPathOf, cratePathOf, cspHashOf, digestOf, formatNotices, formatProblem, idOf, moduleExports, moduleImports, sha256 } from './dist-check.mjs'

const ui = fileURLToPath(new URL('..', import.meta.url))
const repo = join(ui, '..')

/** Where a production build reads and writes. */
export const PATHS = {
  out: join(ui, 'dist'),
  appStage: join(ui, 'dist-stage'),
  kitStage: join(ui, 'kit-stage'),
  shell: join(repo, 'crates/backroom/src/http/shell'),
  catalog: join(repo, 'crates/backroom/lang/panel/en.json'),
  checker: join(ui, 'scripts/dist-check.mjs'),
  schema: join(ui, 'distribution.schema.json'),
  contract: join(ui, 'src/api/contract.schema.json'),
  cargo: join(repo, 'Cargo.toml'),
  crate: join(repo, 'crates/backroom'),
  // Where the builds recorded their modules, and the reviewed inventory they are held to.
  notices: { stage: NOTICE_PATHS.stage, inventory: NOTICE_PATHS.inventory, inventoryDir: ui, modules: NOTICE_PATHS.modules, own: NOTICE_PATHS.own },
}

/** The two inline scripts of the shell, by their `entries.snippets` key. */
const SNIPPETS = { theme: 'theme.js', schemaPrefetch: 'schema-prefetch.js' }
const KIT_DIR = 'kit/v1'
/** The SPA's entry module: the one file the shell links. */
const SCRIPT = 'public/app/app.js'
/** The third-party notices the production build writes beside it. */
const NOTICES = `public/app/${NOTICES_NAME}`

/** What backroom's asset routes send for a file (`asset_content_type` in `spa.rs`). */
export function contentTypeOf(path) {
  const types = [
    [['.js', '.mjs'], 'text/javascript; charset=utf-8'], [['.css'], 'text/css; charset=utf-8'], [['.svg'], 'image/svg+xml'],
    [['.woff2'], 'font/woff2'], [['.woff'], 'font/woff'], [['.png'], 'image/png'], [['.webp'], 'image/webp'], [['.avif'], 'image/avif'],
    [['.gif'], 'image/gif'], [['.jpg', '.jpeg'], 'image/jpeg'], [['.ico'], 'image/x-icon'], [['.wasm'], 'application/wasm'],
    [['.json', '.map'], 'application/json; charset=utf-8'], [['.txt'], 'text/plain; charset=utf-8'],
  ]
  return types.find(([extensions]) => extensions.some((extension) => path.endsWith(extension)))?.[1] ?? 'application/octet-stream'
}

/** Brotli quality 11 in text mode, and Gzip level 9: the same bytes for the same input and Node. */
export function compress(raw) {
  return {
    br: brotliCompressSync(raw, { params: { [zlib.BROTLI_PARAM_MODE]: zlib.BROTLI_MODE_TEXT, [zlib.BROTLI_PARAM_QUALITY]: 11, [zlib.BROTLI_PARAM_SIZE_HINT]: raw.length } }),
    gz: gzipSync(raw, { level: 9 }),
  }
}

/** Every file under `root`, relative to it with `/`, sorted. */
function walk(root, prefix = '') {
  if (!existsSync(root)) return []
  const out = []
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name
    if (entry.isDirectory()) out.push(...walk(join(root, entry.name), rel))
    else out.push(rel)
  }
  return out.sort()
}

/** The backroom crate version from the workspace manifest. */
export function crateVersion(cargo = PATHS.cargo) {
  const match = readFileSync(cargo, 'utf8').match(/\[workspace\.package\][^[]*?\nversion\s*=\s*"([^"]+)"/)
  if (!match) throw new Error(`no [workspace.package] version in ${cargo}`)
  return match[1]
}

/** A distribution failure: the problems, one per line. */
export class DistError extends Error {
  constructor(problems, headline = 'the distribution failed its check') {
    super(`${headline}:\n${problems.map((problem) => `  ${typeof problem === 'string' ? problem : formatProblem(problem)}`).join('\n')}`)
    this.problems = problems
  }
}

/**
 * Writes the distribution into `out` (replacing it) from the staged files and returns its
 * manifest, which it also writes. Nothing is checked yet.
 */
export async function assemble({ out, appStage, kitStage, shell, catalog, checker, version, contract, notices: noticePaths }) {
  rmSync(out, { recursive: true, force: true })
  const put = (path, bytes) => {
    mkdirSync(dirname(join(out, path)), { recursive: true })
    writeFileSync(join(out, path), bytes)
  }
  for (const rel of walk(appStage)) put(`public/app/${rel}`, readFileSync(join(appStage, rel)))
  for (const rel of walk(kitStage)) put(rel === 'kit.js' ? `public/${KIT_DIR}/kit.js` : `authoring/${KIT_DIR}/${rel}`, readFileSync(join(kitStage, rel)))
  for (const name of Object.values(SNIPPETS)) put(`embed/${name}`, readFileSync(join(shell, name)))
  put('embed/shell.example.html', readFileSync(join(shell, 'example.html')))
  put('embed/lang/en.json', readFileSync(catalog))
  put('embed/dist-check.mjs', readFileSync(checker))

  // The third-party notices, from what the builds recorded, held to the reviewed inventory. The
  // records must be a production build's, made under the configuration the inventory pins.
  const records = readRecords(noticePaths.stage)
  const inventory = readInventory(noticePaths.inventory)
  const unreviewed = stagedUnder({ records, inventory })
  if (unreviewed.length) throw new DistError(unreviewed, `the staged builds aren't the reviewed configuration's`)
  const found = notices({
    records,
    ...publicFiles(join(out, 'public/app')),
    inventory,
    inventoryDir: noticePaths.inventoryDir,
    modules: noticePaths.modules,
    own: noticePaths.own,
    entries: noticePaths.entries,
  })
  if (found.problems.length) throw new DistError(found.problems, `the third-party notices don't match ${noticePaths.inventory}`)
  put(NOTICES, formatNotices(found.components))

  const listed = walk(out)
  const siblings = new Set()
  for (const path of listed) {
    if (!path.startsWith('public/') || !(path.endsWith('.js') || path.endsWith('.css'))) continue
    const { br, gz } = compress(readFileSync(join(out, path)))
    put(`${path}.br`, br)
    put(`${path}.gz`, gz)
    siblings.add(`${path}.br`).add(`${path}.gz`)
  }

  const record = (path) => {
    const bytes = readFileSync(join(out, path))
    const hash = sha256(bytes)
    return { bytes, size: bytes.length, sha256: hash, id: idOf(hash) }
  }
  const snippetPaths = new Set(Object.values(SNIPPETS).map((name) => `embed/${name}`))
  const files = listed.map((path) => {
    const { bytes, size, sha256: hash, id } = record(path)
    if (path.startsWith('public/')) {
      const encodings = [['br', '.br'], ['gzip', '.gz']].filter(([, suffix]) => siblings.has(`${path}${suffix}`)).map(([coding, suffix]) => {
        const sibling = record(`${path}${suffix}`)
        return { coding, path: `${path}${suffix}`, size: sibling.size, sha256: sibling.sha256, id: sibling.id }
      })
      return {
        role: 'public', path, url: `${assetPrefix}/${path.slice('public/'.length)}`, contentType: contentTypeOf(path),
        cache: path.startsWith(`public/${KIT_DIR}/`) ? 'revalidate' : CHUNK.test(path) ? 'immutable' : 'versioned', size, sha256: hash, id, encodings,
      }
    }
    if (path.startsWith('authoring/')) return { role: 'authoring', path, size, sha256: hash, id }
    return { role: 'embedding', path, size, sha256: hash, id, ...(snippetPaths.has(path) ? { cspHash: cspHashOf(bytes) } : {}) }
  })

  const kit = `public/${KIT_DIR}/kit.js`
  const harness = `authoring/${KIT_DIR}/testing.js`
  const declarations = listed.filter((path) => path.startsWith('authoring/') && path.endsWith('.d.ts'))
  const abiText = existsSync(join(out, `authoring/${KIT_DIR}/abi.d.ts`)) ? readFileSync(join(out, `authoring/${KIT_DIR}/abi.d.ts`), 'utf8') : ''
  const modules = {}
  if (existsSync(join(out, harness))) modules[harness] = moduleExports(readFileSync(join(out, harness), 'utf8'))
  if (existsSync(join(out, kit))) {
    // The kit's exports as Node sees them when it imports the module.
    const url = `${pathToFileURL(join(out, kit)).href}?${record(kit).id}`
    modules[kit] = Object.keys(await import(url)).sort()
  }
  const fonts = listed
    .filter((path) => path.startsWith('public/app/') && path.endsWith('.woff2'))
    .map((path) => ({ path, script: path.includes('cyrillic') ? 'cyrillic' : 'latin' }))
    .sort((a, b) => (a.script === b.script ? (a.path < b.path ? -1 : 1) : a.script === 'latin' ? -1 : 1))

  // What `app.js` loads up front (its static imports, and theirs): a shell may preload them.
  const preload = new Set()
  const pending = [SCRIPT]
  while (pending.length) {
    const at = pending.pop()
    if (!existsSync(join(out, at))) continue
    for (const name of moduleImports(readFileSync(join(out, at), 'utf8')).static) {
      const target = `public/app/${name}`
      if (preload.has(target)) continue
      preload.add(target)
      pending.push(target)
    }
  }

  const manifest = {
    format: 1,
    name: 'backroom-ui',
    version,
    digest: '',
    assetPrefix,
    protocol: {
      contract: `sha256:${sha256(contract)}`,
      bootstrapElement: 'backroom-bootstrap',
      kitAbi: Number(abiText.match(/readonly\s+abi:\s*(\d+)/)?.[1] ?? 0),
      modules: Object.fromEntries(Object.keys(modules).sort().map((path) => [path, modules[path]])),
    },
    entries: {
      script: SCRIPT,
      preload: [...preload].sort(),
      stylesheet: 'public/app/app.css',
      fonts,
      kit,
      harness,
      declarations,
      snippets: { theme: `embed/${SNIPPETS.theme}`, schemaPrefetch: `embed/${SNIPPETS.schemaPrefetch}`, shellExample: 'embed/shell.example.html' },
      catalog: 'embed/lang/en.json',
      checker: 'embed/dist-check.mjs',
      notices: { path: NOTICES, components: found.components.map(({ name, version, license, sha256: hash }) => ({ name, version, license, sha256: hash })) },
    },
    files,
  }
  manifest.digest = digestOf(manifest)
  return manifest
}

/** Writes `manifest` as `distribution.json` in `out`. */
export function writeManifest(out, manifest) {
  writeFileSync(join(out, MANIFEST), `${JSON.stringify(manifest, null, 2)}\n`)
}

/** The schema's errors for `manifest` (none when valid). Loads Ajv only here. */
export async function schemaErrors(manifest, schemaPath = PATHS.schema) {
  const { default: Ajv2020 } = await import('ajv/dist/2020.js')
  const { default: addFormats } = await import('ajv-formats')
  const ajv = new Ajv2020({ strict: true, allErrors: true })
  addFormats(ajv)
  // schemars' numeric formats only name the Rust type; `minimum` and the type do the checking.
  for (const format of ['int8', 'int16', 'int32', 'int64', 'uint8', 'uint16', 'uint32', 'uint64', 'uint', 'int', 'float', 'double']) ajv.addFormat(format, true)
  const validate = ajv.compile(JSON.parse(readFileSync(schemaPath, 'utf8')))
  return validate(manifest) ? [] : validate.errors.map((error) => `${error.instancePath || '/'} ${error.message}${error.params?.additionalProperty ? ` (${error.params.additionalProperty})` : ''}`)
}

/**
 * The crate's projection of a distribution: crate path → the file in `out` it copies. The
 * embedding files have their source in the crate already and aren't copied.
 */
export function projection(out, manifest) {
  const map = new Map([[`dist/${MANIFEST}`, join(out, MANIFEST)]])
  const add = (cratePath, path) => {
    if (map.has(cratePath)) throw new DistError([`${path} and another file land on ${cratePath}`], 'the crate projection collides')
    map.set(cratePath, join(out, path))
  }
  for (const file of manifest.files) {
    if (file.role === 'embedding') continue
    add(cratePathOf(file.path), file.path)
    if (file.role === 'public') for (const encoding of file.encodings) add(crateEncodingPathOf(encoding.path), encoding.path)
  }
  return map
}

const ROOTS = ['dist', 'dist-compressed']
const lstatOrNull = (path) => {
  try {
    return lstatSync(path)
  } catch {
    return null
  }
}

/**
 * Brings `crate`'s `dist/` and `dist-compressed/` in line with the projection of the distribution
 * in `out`. Every target is resolved first: one behind a link, or outside the two directories, is
 * refused before anything is written. A file is written only when its bytes differ (so unchanged
 * files keep their mtimes and the crate isn't rebuilt for nothing), through a temporary file and a
 * rename. Everything else in the two directories is removed, except `.gitkeep`; a link is removed
 * itself, never what it points to.
 */
export function syncCrate(out, crate, manifest) {
  const map = projection(out, manifest)
  for (const root of ROOTS) {
    const at = join(crate, root)
    const stat = lstatOrNull(at)
    if (stat?.isSymbolicLink() || (stat && !stat.isDirectory())) throw new DistError([`${at} isn't a directory`], 'the crate sync refused')
    if (!stat) mkdirSync(at, { recursive: true })
  }
  const realRoots = Object.fromEntries(ROOTS.map((root) => [root, realpathSync(join(crate, root))]))
  for (const rel of map.keys()) {
    const segments = rel.split('/')
    let at = crate
    for (const segment of segments) {
      at = join(at, segment)
      const stat = lstatOrNull(at)
      if (!stat) break
      if (stat.isSymbolicLink()) throw new DistError([`${rel}: ${at} is a link`], 'the crate sync refused')
    }
    let parent = dirname(join(crate, rel))
    while (!existsSync(parent)) parent = dirname(parent)
    const real = realpathSync(parent)
    const root = realRoots[segments[0]]
    if (!root || (real !== root && !real.startsWith(`${root}${sep}`))) throw new DistError([`${rel} resolves outside ${segments[0]}/`], 'the crate sync refused')
  }
  const write = (rel, source) => {
    const target = join(crate, rel)
    const bytes = readFileSync(source)
    const stat = lstatOrNull(target)
    if (stat?.isFile() && readFileSync(target).equals(bytes)) return
    mkdirSync(dirname(target), { recursive: true })
    const temporary = `${target}.${process.pid}.tmp`
    writeFileSync(temporary, bytes)
    renameSync(temporary, target)
  }
  // The manifest goes last, after the files and the pruning: the crate's generator copies files by
  // the names it lists, so a sync that stops partway (or a build reading the crate meanwhile) never
  // pairs a new manifest with old files.
  const manifestPath = `dist/${MANIFEST}`
  for (const [rel, source] of map) if (rel !== manifestPath) write(rel, source)
  const prune = (dir, rel) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name)
      const child = `${rel}/${entry.name}`
      if (entry.isDirectory()) {
        prune(path, child)
        if (!readdirSync(path).length) rmdirSync(path)
      } else if (entry.name !== '.gitkeep' && !map.has(child) && !inFlight(entry.name)) {
        unlinkSync(path)
      }
    }
  }
  for (const root of ROOTS) prune(join(crate, root), root)
  write(manifestPath, map.get(manifestPath))
}

/** A temporary file of a sync that is still running (its process is alive), which isn't ours to prune. */
function inFlight(name) {
  const match = /\.(\d+)\.tmp$/.exec(name)
  if (!match || Number(match[1]) === process.pid) return false
  try {
    process.kill(Number(match[1]), 0)
    return true
  } catch (error) {
    return error.code === 'EPERM'
  }
}

/**
 * The whole pipeline: assemble, write the manifest, validate it, check the files, and only then
 * sync the crate (when `crate` is given). `tamper` edits the manifest before it is written (the
 * self-test's way of making the writer wrong).
 */
export async function produce(options) {
  // Built beside `out` and swapped in only once it validates and checks, so a failed build leaves
  // the last good distribution in place.
  const out = options.out
  const staging = `${out}.staging-${process.pid}`
  let manifest
  try {
    manifest = await assemble({ ...options, out: staging })
    options.tamper?.(manifest)
    writeManifest(staging, manifest)
    const errors = await schemaErrors(manifest, options.schema)
    if (errors.length) throw new DistError(errors, `${MANIFEST} doesn't match ${options.schema}`)
    writeFileSync(join(staging, SCHEMA), readFileSync(options.schema))
    const problems = checkDir(staging, { inventory: readInventory(options.notices.inventory) })
    if (problems.length) throw new DistError(problems)
    const old = `${out}.old-${process.pid}`
    rmSync(old, { recursive: true, force: true })
    if (existsSync(out)) renameSync(out, old)
    renameSync(staging, out)
    rmSync(old, { recursive: true, force: true })
  } finally {
    rmSync(staging, { recursive: true, force: true })
  }
  if (options.crate) syncCrate(out, options.crate, manifest)
  return manifest
}

async function build() {
  for (const stage of [PATHS.appStage, PATHS.kitStage, PATHS.notices.stage]) {
    if (!existsSync(stage)) throw new Error(`${stage} is missing: run \`vite build\` and \`node scripts/kit.mjs\` first (\`npm run build\` runs all three)`)
  }
  // The builds already held their configuration to the reviewed one, unless they ran as the
  // draft's: the distribution is never assembled from those.
  const pinned = buildPin()
  if (pinned.length) throw new Error(`the build's configuration isn't the reviewed one: ${pinned.join('; ')}`)
  const manifest = await produce({ ...PATHS, version: crateVersion(), contract: readFileSync(PATHS.contract) })
  rmSync(PATHS.appStage, { recursive: true, force: true })
  rmSync(PATHS.kitStage, { recursive: true, force: true })
  rmSync(PATHS.notices.stage, { recursive: true, force: true })
  const size = manifest.files.reduce((sum, file) => sum + file.size, 0)
  console.log(`dist: ${manifest.files.length} files, ${size} bytes, ${manifest.digest}`)
}

// ---------------------------------------------------------------------------------------------
// The self-test: synthetic distributions (small fake files, real Brotli and Gzip), each case with
// its complete set of problem codes.

const LATIN = Buffer.from('latin font bytes')
const CYRILLIC = Buffer.from('cyrillic font bytes')
const fontUrl = (name, bytes) => `${assetPrefix}/app/${name}?id=${idOf(sha256(bytes))}`
/** The synthetic build's npm packages, by name: what its records bring in. */
const PACKAGES = {
  react: { version: '19.3.1', license: 'MIT', text: 'The MIT License (react)' },
  scheduler: { version: '0.28.0', license: 'MIT', text: 'The MIT License (scheduler)' },
}
const FONT_LICENSE = 'SIL Open Font License, Version 1.1'
const textHash = (text) => sha256(Buffer.from(text.trim()))

/** The reviewed inventory of a synthetic build with `packages` and the two fonts. */
function inventoryOf(packages) {
  return {
    components: [
      { name: 'Inter', version: '4.1.1', license: 'OFL-1.1', sha256: textHash(FONT_LICENSE), text: 'OFL.txt' },
      ...Object.entries(packages).map(([name, { version, license, text }]) => ({ name, version, license, sha256: textHash(text) })),
    ],
    assets: {
      'inter-cyrillic.woff2': { component: 'Inter', sha256: sha256(CYRILLIC) },
      'inter-latin.woff2': { component: 'Inter', sha256: sha256(LATIN) },
    },
    build: { files: SYNTHETIC_CONFIG, absent: DISCOVERED },
  }
}
/** The synthetic build's configuration files' hashes, as its inventory pins them and its records say. */
const SYNTHETIC_CONFIG = { 'vite.config.ts': sha256(Buffer.from('export default {}\n')) }
const STYLE = `body{color:#111}@font-face{src:url(${fontUrl('inter-latin.woff2', LATIN)})}@font-face{src:url("${fontUrl('inter-cyrillic.woff2', CYRILLIC)}")}.i{background:url(data:image/png;base64,AAAA)}`

/** The synthetic build's chunks: named by a (made-up) content hash, as the real build names them. */
const CORE = 'core-AbCd1234.js'
const RUNTIME = 'rolldown-runtime-Zz_9-0aa.js'
const PART = 'ChartView-Xy12_-ab.js'

/** Staged files for a synthetic build under `root`; `change` edits them before they are written. */
function stage(root, change = () => {}) {
  const files = {
    // Where the build is staged, for a change that needs absolute paths.
    root,
    app: {
      // The entry loads its core up front, which loads the runtime and imports a part on demand.
      'app.js': `import"./${CORE}";${`const api="/admin/api/v2",svg="http://www.w3.org/2000/svg";console.log(api,svg);`.repeat(20)}`,
      // Its on-demand import is a template literal, as the bundler writes it.
      [CORE]: `import{r}from"./${RUNTIME}";export const c=r;const later=()=>import(\`./${PART}\`);later();`,
      [RUNTIME]: 'export const r=1;',
      [PART]: `import{c}from"./${CORE}";console.log(c);`,
      'app.css': STYLE,
      'inter-latin.woff2': LATIN,
      'inter-cyrillic.woff2': CYRILLIC,
    },
    kit: {
      'kit.js': 'function a(){}function b(){}function c(){}export{a as defineElement,b as emitChange,c as h};',
      'testing.js': `const k="${assetPrefix}/kit/v1/kit.js";function s(){return k}export{s as setupDom};`,
      'abi.d.ts': 'export interface HostV1 {\n    readonly abi: 1;\n}\nexport interface DisplayHostV1 {\n    readonly abi: 1;\n}\n',
      'kit.d.ts': "export type * from './abi.js';\nexport declare function defineElement(): void;\nexport declare function h(tag: string): HTMLElement;\nexport declare function h(tag: 'a'): HTMLAnchorElement;\nexport declare function emitChange(): void;\n",
      'testing.d.ts': 'export interface Options {\n}\nexport declare function setupDom(): void;\n',
    },
    // What each build recorded (paths below `root`, or a bundler's virtual id), the packages in
    // `node_modules`, and the inventory reviewed for them, before `change` edits any of it.
    records: {
      app: ['src/main.tsx', 'node_modules/react/index.js', 'node_modules/scheduler/index.js'],
      kit: ['src/extensions/kit.ts'],
      'kit-testing': ['src/extensions/kit-testing.ts'],
    },
    packages: structuredClone(PACKAGES),
    inventory: inventoryOf(PACKAGES),
    // What every record says it was built under.
    made: { mode: 'production', files: { ...SYNTHETIC_CONFIG } },
  }
  change(files)
  const appStage = join(root, 'app-stage')
  const kitStage = join(root, 'kit-stage')
  for (const [dir, entries] of [[appStage, files.app], [kitStage, files.kit]]) {
    for (const [name, bytes] of Object.entries(entries)) {
      mkdirSync(dirname(join(dir, name)), { recursive: true })
      writeFileSync(join(dir, name), bytes)
    }
  }
  const catalog = join(root, 'en.json')
  writeFileSync(catalog, '{"shell.loading":"Loading {brand}…"}\n')
  const notices = { stage: join(root, 'third-party-stage'), inventory: join(root, 'third-party.json'), inventoryDir: root, modules: join(root, 'node_modules'), own: join(root, 'src') }
  for (const [name, { version, license, text, files: extra = {} }] of Object.entries(files.packages)) {
    const dir = join(notices.modules, name)
    mkdirSync(dir, { recursive: true })
    writeFileSync(join(dir, 'package.json'), JSON.stringify({ name, version, license }))
    if (text !== null) writeFileSync(join(dir, 'LICENSE'), text)
    for (const [file, bytes] of Object.entries(extra)) writeFileSync(join(dir, file), bytes)
  }
  writeFileSync(join(root, 'OFL.txt'), FONT_LICENSE)
  mkdirSync(notices.stage, { recursive: true })
  for (const [label, modules] of Object.entries(files.records)) {
    writeFileSync(join(notices.stage, `${label}.json`), JSON.stringify({ modules: modules.map((id) => (/^[\0/\\]/.test(id) ? id : join(root, id))), build: files.made }))
  }
  writeFileSync(notices.inventory, JSON.stringify(files.inventory))
  return { appStage, kitStage, catalog, notices }
}

async function selfTest() {
  const scratch = mkdtempSync(join(tmpdir(), 'backroom-dist-'))
  const failures = []
  let cases = 0
  const expectCodes = (name, problems, codes) => {
    cases += 1
    const got = problems.map((problem) => problem.code).sort()
    const want = [...codes].sort()
    if (got.length !== want.length || got.some((code, i) => code !== want[i])) {
      failures.push(`${name}: expected [${want.join(', ')}], got [${got.join(', ')}]${problems.length ? `\n      ${problems.map(formatProblem).join('\n      ')}` : ''}`)
    }
  }
  const expectTrue = (name, condition, detail = '') => {
    cases += 1
    if (!condition) failures.push(`${name}${detail ? `: ${detail}` : ''}`)
  }
  let counter = 0
  const fresh = (label) => join(scratch, `${String(++counter).padStart(2, '0')}-${label}`)
  const base = { shell: PATHS.shell, checker: PATHS.checker, schema: PATHS.schema, version: '0.0.0-self-test', contract: Buffer.from('{"contract":true}\n') }
  /** Builds a synthetic distribution; `{ out, manifest }` or `{ out, error }`. */
  const synthetic = async (label, change, options = {}) => {
    const root = fresh(label)
    const out = join(root, 'dist')
    try {
      const manifest = await produce({ ...base, ...stage(root, change), out, ...options })
      return { root, out, manifest }
    } catch (error) {
      if (!(error instanceof DistError)) throw error
      return { root, out, error }
    }
  }
  const problemsOf = (result) => result.error?.problems.filter((problem) => typeof problem === 'object') ?? []
  /** A copy of the clean distribution, changed by `edit(dir)`. */
  const clean = await synthetic('clean')
  const copy = (label, edit) => {
    const dir = fresh(label)
    cpSync(clean.out, dir, { recursive: true })
    edit(dir)
    return dir
  }
  const rewriteManifest = (dir, edit, { digest = true } = {}) => {
    const manifest = JSON.parse(readFileSync(join(dir, MANIFEST), 'utf8'))
    edit(manifest)
    if (digest) manifest.digest = digestOf(manifest)
    writeManifest(dir, manifest)
  }
  const flip = (path) => {
    const bytes = readFileSync(path)
    bytes[bytes.length - 2] ^= 1
    writeFileSync(path, bytes)
  }

  try {
    // 1. A clean build passes, its manifest validates, and a second build has the same digest.
    expectCodes('1 clean build', problemsOf(clean), [])
    expectTrue('1 the manifest validates', clean.manifest && !(await schemaErrors(clean.manifest, PATHS.schema)).length)
    // Every later case starts from the clean build, so without one there is nothing to test.
    const why = clean.error && [clean.error.message, ...clean.error.problems.map((problem) => (typeof problem === 'object' ? formatProblem(problem) : problem))].join('; ')
    expectTrue('1 the clean build succeeds', !clean.error, why)
    if (clean.error) throw NO_CLEAN_BUILD
    const again = await synthetic('again')
    expectTrue('1 a rebuild has the same digest', again.manifest?.digest === clean.manifest?.digest, `${again.manifest?.digest} vs ${clean.manifest?.digest}`)
    expectTrue('1 the chunks are immutable, the entry versioned', clean.manifest.files.filter((file) => file.cache === 'immutable').map((file) => file.path).join() === [CORE, PART, RUNTIME].map((name) => `public/app/${name}`).sort().join() && clean.manifest.files.find((file) => file.path === 'public/app/app.js').cache === 'versioned')
    expectTrue('1 preload is what the entry loads up front', clean.manifest.entries.preload.join() === [CORE, RUNTIME].map((name) => `public/app/${name}`).join(), clean.manifest.entries.preload.join())
    expectTrue('1 the snippets carry their CSP hash', clean.manifest.files.filter((file) => file.cspHash).map((file) => file.path).join() === 'embed/schema-prefetch.js,embed/theme.js')

    // 2. A changed byte in a public, an authoring and an embedding file.
    for (const path of ['public/app/app.js', 'authoring/kit/v1/testing.d.ts', 'authoring/kit/v1/abi.d.ts', 'embed/lang/en.json']) {
      expectCodes(`2 changed ${path}`, checkDir(copy('changed', (dir) => flip(join(dir, path)))), ['file.changed'])
    }
    // 3. A missing font the stylesheet still references.
    expectCodes('3 missing declarations', checkDir(copy('missing', (dir) => rmSync(join(dir, 'authoring/kit/v1/abi.d.ts')))), ['file.missing'])
    expectCodes('3 missing font', checkDir(copy('missing', (dir) => rmSync(join(dir, 'public/app/inter-cyrillic.woff2')))), ['file.missing'])
    // 4. Unexpected files; a `.gitkeep` is ignored.
    expectCodes('4 unexpected public file', checkDir(copy('unexpected', (dir) => writeFileSync(join(dir, 'public/app/extra.js'), 'x'))), ['file.unexpected'])
    expectCodes('4 unexpected authoring file', checkDir(copy('unexpected', (dir) => writeFileSync(join(dir, 'authoring/kit/v1/extra.d.ts'), 'x'))), ['file.unexpected'])
    expectCodes('4 a stray file at the top', checkDir(copy('unexpected', (dir) => writeFileSync(join(dir, 'stray.js'), 'x'))), ['file.unexpected'])
    expectCodes('4 a stray directory at the top', checkDir(copy('unexpected', (dir) => { mkdirSync(join(dir, 'old')); writeFileSync(join(dir, 'old/app.js'), 'x') })), ['file.unexpected'])
    expectCodes('4 .gitkeep', checkDir(copy('gitkeep', (dir) => writeFileSync(join(dir, 'public/.gitkeep'), ''))), [])
    // 5. A sibling that decodes to other bytes, recorded as it is: only decoding can tell.
    expectCodes('5 a sibling of other bytes', checkDir(copy('decode', (dir) => {
      const other = compress(Buffer.from('console.log("other")')).br
      writeFileSync(join(dir, 'public/app/app.js.br'), other)
      rewriteManifest(dir, (manifest) => {
        const encoding = manifest.files.find((file) => file.path === 'public/app/app.js').encodings.find((entry) => entry.coding === 'br')
        Object.assign(encoding, { size: other.length, sha256: sha256(other), id: idOf(sha256(other)) })
      })
    })), ['encoding.decode'])
    // 6. Stylesheet references: an unlisted font, a wrong id, outside the prefix; `data:` is fine.
    const withCss = (css) => (files) => { files.app['app.css'] = css }
    expectCodes('6 url() of an unlisted font', problemsOf(await synthetic('css', withCss(`${STYLE}@font-face{src:url(${assetPrefix}/app/gone.woff2)}`))), ['ref.unresolved'])
    expectCodes('6 url() with a wrong id', problemsOf(await synthetic('css', withCss(STYLE.replace(idOf(sha256(LATIN)), '0123456789abcdef')))), ['ref.id'])
    expectCodes('6 url() outside the prefix', problemsOf(await synthetic('css', withCss(`${STYLE}.x{background:url(/elsewhere/x.png)}`))), ['ref.prefix'])
    expectCodes('6 url() without its id', problemsOf(await synthetic('css', withCss(STYLE.replace(`?id=${idOf(sha256(LATIN))}`, '')))), ['ref.id'])
    const SHELL = 'embed/shell.example.html'
    expectCodes('6 a shell link without its id', checkDir(copy('shell-id', (dir) => {
      const text = readFileSync(join(dir, SHELL), 'utf8').replace('?id={{app.css}}', '')
      writeFileSync(join(dir, SHELL), text)
      rewriteManifest(dir, (manifest) => {
        Object.assign(manifest.files.find((file) => file.path === SHELL), { size: Buffer.byteLength(text), sha256: sha256(text), id: idOf(sha256(text)) })
      })
    })), ['ref.id'])
    expectCodes('6 a data: url()', problemsOf(await synthetic('css', withCss(`${STYLE}.y{background:url('data:image/svg+xml,<svg/>')}`))), [])
    // 7. A script literal naming a file under the prefix that isn't there.
    expectCodes('7 a literal to a missing file', problemsOf(await synthetic('js', (files) => { files.app['app.js'] += `import("${assetPrefix}/app/chunk.js");` })), ['ref.unresolved'])
    // 7b. Chunks: an import of a chunk that isn't there, of a file by a name without its id, a
    // preload list that isn't what the entry loads up front, and `immutable` on a file not named
    // by its content hash.
    expectCodes('7b an import of a missing chunk', problemsOf(await synthetic('chunk', (files) => { files.app[PART] += 'import("./gone-AbCd1234.js");' })), ['ref.unresolved'])
    expectCodes('7b a template-literal import of a missing chunk', problemsOf(await synthetic('chunk', (files) => { files.app[CORE] += 'import(`./gone-AbCd1234.js`);' })), ['ref.unresolved'])
    expectTrue('7b a template-literal import is an on-demand import', moduleImports('import(`./a-AbCd1234.js`);import(`./${x}.js`)').dynamic.join() === 'a-AbCd1234.js')
    // The real build's core, when there is one: its screens load on demand, and the check sees them.
    const realCore = existsSync(join(PATHS.out, 'public/app')) ? readdirSync(join(PATHS.out, 'public/app')).find((name) => /^core-.*\.js$/.test(name)) : undefined
    if (realCore) {
      const dynamic = moduleImports(readFileSync(join(PATHS.out, 'public/app', realCore), 'utf8')).dynamic
      expectTrue("7b the real core's on-demand chunks are found", dynamic.some((name) => name.startsWith('ChartView-')), dynamic.join(', ') || 'none')
    }
    expectCodes('7b an import of a versioned file', problemsOf(await synthetic('chunk', (files) => { files.app['helper.js'] = 'export const h=1;'; files.app[PART] += 'import("./helper.js");' })), ['ref.id'])
    expectCodes('7b a preload list that misses a chunk', checkDir(copy('preload', (dir) => rewriteManifest(dir, (manifest) => { manifest.entries.preload = manifest.entries.preload.slice(1) }))), ['ref.preload'])
    expectCodes('7b immutable on a name without a hash', checkDir(copy('immutable', (dir) => rewriteManifest(dir, (manifest) => { manifest.files.find((file) => file.path === 'public/app/app.css').cache = 'immutable' }))), ['path.immutable'])
    expectCodes('7b a script without its Gzip sibling', checkDir(copy('no-gzip', (dir) => rewriteManifest(dir, (manifest) => {
      const file = manifest.files.find((entry) => entry.path === `public/app/${CORE}`)
      rmSync(join(dir, `public/app/${CORE}.gz`))
      file.encodings = file.encodings.filter((encoding) => encoding.coding !== 'gzip')
    }))), ['encoding.missing'])
    // 8. Public files backroom can't serve.
    expectCodes('8 a subdirectory of app/', problemsOf(await synthetic('sub', (files) => { files.app['sub/x.js'] = 'x' })), ['path.unservable'])
    expectCodes('8 a second file in public/kit/', checkDir(copy('kit2', (dir) => {
      writeFileSync(join(dir, 'public/kit/v1/other.svg'), 'x')
      rewriteManifest(dir, (manifest) => {
        const hash = sha256(Buffer.from('x'))
        manifest.files.push({ role: 'public', path: 'public/kit/v1/other.svg', url: `${assetPrefix}/kit/v1/other.svg`, contentType: 'image/svg+xml', cache: 'revalidate', size: 1, sha256: hash, id: idOf(hash), encodings: [] })
        manifest.files.sort((a, b) => (a.path < b.path ? -1 : 1))
      })
    })), ['path.unservable'])
    expectCodes('8 a source map', problemsOf(await synthetic('map', (files) => { files.app['app.js.map'] = '{}' })), ['path.extension'])
    // 9. A public and an authoring file on one crate path.
    expectCodes('9 a crate path collision', checkDir(copy('collision', (dir) => {
      cpSync(join(dir, 'public/kit/v1/kit.js'), join(dir, 'authoring/kit/v1/kit.js'))
      rewriteManifest(dir, (manifest) => {
        const kit = manifest.files.find((file) => file.path === 'public/kit/v1/kit.js')
        manifest.files.push({ role: 'authoring', path: 'authoring/kit/v1/kit.js', size: kit.size, sha256: kit.sha256, id: kit.id })
        manifest.files.sort((a, b) => (a.path < b.path ? -1 : 1))
      })
    })), ['path.collision'])
    // 10. A manifest the schema refuses is never synced.
    for (const [what, tamper] of [
      ['an unknown key', (manifest) => { manifest.builtAt = 'today' }],
      ['url on an authoring file', (manifest) => { manifest.files.find((file) => file.role === 'authoring').url = '/x' }],
    ]) {
      const crate = fresh('crate')
      const result = await synthetic('schema', () => {}, { crate, tamper })
      expectTrue(`10 the schema refuses ${what}`, result.error && /doesn't match/.test(result.error.message), result.error?.message ?? 'it built')
      expectTrue(`10 nothing is synced after ${what}`, !existsSync(crate))
    }
    // 11. A stale digest.
    expectCodes('11 a stale digest', checkDir(copy('digest', (dir) => rewriteManifest(dir, (manifest) => { manifest.version = 'other' }, { digest: false }))), ['manifest.digest'])
    // 12. A changed snippet with its old record; an unchanged snippet with a wrong CSP hash.
    expectCodes('12 a changed snippet', checkDir(copy('snippet', (dir) => flip(join(dir, 'embed/theme.js')))), ['file.changed'])
    expectCodes('12 a wrong cspHash', checkDir(copy('csp', (dir) => rewriteManifest(dir, (manifest) => {
      manifest.files.find((file) => file.path === 'embed/theme.js').cspHash = manifest.files.find((file) => file.path === 'embed/schema-prefetch.js').cspHash
    }))), ['snippet.csp'])
    // 13. Exports and the ABI against the declarations. The manifest lists what the module exports,
    // so a declaration the module lacks is the declarations' problem.
    const extraDeclaration = await synthetic('exports', (files) => { files.kit['kit.d.ts'] += 'export declare const paths: unknown;\n' })
    expectCodes('13 declarations promise an export the module lacks', problemsOf(extraDeclaration), ['protocol.exports'])
    expectTrue('13 the manifest lists the module, not the declarations', /the declarations export/.test(problemsOf(extraDeclaration)[0]?.detail ?? ''), problemsOf(extraDeclaration)[0]?.detail)
    expectCodes('13 abi literals that disagree', problemsOf(await synthetic('abi', (files) => { files.kit['abi.d.ts'] = files.kit['abi.d.ts'].replace(/abi: 1;\n}\n$/, 'abi: 2;\n}\n') })), ['protocol.abi'])
    // 13b. The shipped checker holds the notices to the manifest and to what the files carry.
    const { rewriteNotice } = await import('./tamper.mjs')
    const NOTICES_AT = `public/app/${NOTICES_NAME}`
    const inventory = JSON.parse(readFileSync(join(clean.root, 'third-party.json'), 'utf8'))
    const notice = (label, name, options = {}) => copy(label, (dir) => rewriteNotice({ file: join(dir, NOTICES_AT), manifestPath: join(dir, MANIFEST), name, ...options }))
    const rewriteNotices = (label, edit) => copy(label, (dir) => {
      const text = edit(readFileSync(join(dir, NOTICES_AT), 'utf8'))
      writeFileSync(join(dir, NOTICES_AT), text)
      rewriteManifest(dir, (manifest) => { Object.assign(manifest.files.find((file) => file.path === NOTICES_AT), { size: Buffer.byteLength(text), sha256: sha256(Buffer.from(text)), id: idOf(sha256(Buffer.from(text))) }) })
    })
    const listedComponents = clean.manifest.entries.notices?.components ?? []
    expectTrue('13b the manifest lists the notices with their texts\' hashes', clean.manifest.entries.notices?.path === NOTICES_AT && listedComponents.map((component) => component.name).join() === 'Inter,react,scheduler' && listedComponents.every((component) => inventory.components.some((listed) => listed.name === component.name && listed.sha256 === component.sha256)), JSON.stringify(clean.manifest.entries.notices))
    expectCodes('13b the build agrees with its inventory', checkDir(clean.out, { inventory }), [])
    expectCodes('13b the notices removed', checkDir(copy('notices', (dir) => rmSync(join(dir, NOTICES_AT)))), ['file.missing'])
    expectCodes("13b a listed component's notice cut", checkDir(notice('notices', 'react')), ['notice.missing'])
    const both = notice('notices', 'react', { unlist: true })
    expectCodes('13b a component cut from the file and the manifest alike', checkDir(both), [])
    expectCodes('13b the same, against the inventory', checkDir(both, { inventory }), ['notice.inventory'])
    expectCodes("13b the fonts' notice cut from both", checkDir(notice('notices', 'Inter', { unlist: true })), ['notice.missing'])
    expectCodes('13b a notice the manifest drops', checkDir(copy('notices', (dir) => rewriteManifest(dir, (manifest) => { manifest.entries.notices.components = manifest.entries.notices.components.filter((component) => component.name !== 'react') }))), ['notice.unlisted'])
    expectCodes('13b no notices in the manifest', checkDir(copy('notices', (dir) => rewriteManifest(dir, (manifest) => { delete manifest.entries.notices }))), ['notice.missing'])
    expectCodes("13b a license text cut short", checkDir(notice('notices', 'react', { text: 'MIT License' })), ['notice.changed'])
    const rehashed = notice('notices', 'react', { text: 'MIT License', rehash: true })
    expectCodes('13b a license text cut short, its hash re-recorded', checkDir(rehashed), [])
    expectCodes('13b the same, against the inventory', checkDir(rehashed, { inventory }), ['notice.inventory', 'notice.inventory'])
    expectCodes('13b an empty notice', checkDir(rewriteNotices('notices', (text) => text.replace(PACKAGES.react.text, ''))), ['notice.missing'])
    expectCodes('13b a malformed heading', checkDir(rewriteNotices('notices', (text) => `${text}\n${'='.repeat(80)}\nno version here\n${'='.repeat(80)}\n\ntext\n`)), ['notice.unlisted'])
    const BANNER = '/*! tailwindcss v4.3.5 | MIT License | https://tailwindcss.com */'
    const tailwind = (files) => {
      files.app['app.css'] = `${BANNER}\n${STYLE}`
      files.packages.tailwindcss = { version: '4.3.5', license: 'MIT', text: 'The MIT License (tailwindcss)', files: { 'index.css': '@layer theme;' } }
      files.records.app.push('node_modules/tailwindcss/index.css')
      files.inventory.components.push({ name: 'tailwindcss', version: '4.3.5', license: 'MIT', sha256: textHash('The MIT License (tailwindcss)') })
    }
    const styled = await synthetic('banner', tailwind)
    expectCodes("13b a stylesheet's banner with its package's notice", problemsOf(styled), [])
    if (styled.manifest) {
      const unstyled = fresh('banner-cut')
      cpSync(styled.out, unstyled, { recursive: true })
      rewriteNotice({ file: join(unstyled, NOTICES_AT), manifestPath: join(unstyled, MANIFEST), name: 'tailwindcss', unlist: true })
      expectCodes("13b a stylesheet's banner whose notice is cut from both", checkDir(unstyled), ['notice.missing'])
    }

    // 13c. The build makes the notices from what its builds recorded and holds them to the
    // reviewed inventory: each of these fails the build, with nothing written.
    const refused = async (name, change, pattern) => {
      const result = await synthetic('inventory', change)
      const said = result.error?.problems.map((problem) => (typeof problem === 'string' ? problem : formatProblem(problem))).join('; ') ?? ''
      expectTrue(`13c ${name}`, Boolean(result.error) && pattern.test(said), result.error ? said : 'it built')
    }
    await refused('a component the generator leaves out (Scheduler recorded by no build)', (files) => { files.records.app = files.records.app.filter((id) => !id.includes('scheduler')) }, /scheduler 0\.28\.0 \(MIT\) is in the inventory but nothing bundled brings it in/)
    await refused("a license text cut to its first words (React's)", (files) => { files.packages.react.text = 'MIT License' }, /react 19\.3\.1 \(MIT\)'s license text has sha256 [0-9a-f]{64}; the inventory reviewed/)
    await refused('a bundled package the inventory lacks', (files) => { files.packages.clsx = { version: '2.1.1', license: 'MIT', text: 'The MIT License (clsx)' }; files.records.app.push('node_modules/clsx/dist/clsx.mjs') }, /clsx 2\.1\.1 \(MIT\) is bundled but not in the inventory/)
    await refused('another version than the reviewed one', (files) => { files.packages.react.version = '19.4.0' }, /react 19\.4\.0 \(MIT\) is bundled; the inventory has react 19\.3\.1 \(MIT\)/)
    await refused('a package without a license file', (files) => { files.packages.react.text = null }, /react 19\.3\.1 \(.*\) has no license file/)
    await refused('a bundler module nobody owns', (files) => { files.records.app.push('\0rolldown/unknown.js') }, /has no known owner/)
    await refused('a module outside every package and backroom', (files) => { files.records.app.push('/elsewhere/lib.js') }, /\/elsewhere\/lib\.js is outside backroom's sources/)
    await refused("a file of the repository outside backroom's sources", (files) => { files.records.app.push('examples/bundle.js') }, /examples\/bundle\.js is outside backroom's sources/)
    await refused('a scan pattern outside backroom\'s sources', (files) => { files.records.app.push('test/**/*.{js,ts}') }, /test\/\*\*\/\*\.\{js,ts\} is outside backroom's sources/)
    await refused('an unreviewed file of a vendored directory', (files) => { files.inventory.vendored = ['src/fonts']; files.records.app.push('src/fonts/extra.woff2') }, /src\/fonts\/extra\.woff2 is in a vendored directory but isn't a reviewed asset source/)
    await refused("a kit build that recorded nothing", (files) => { delete files.records.kit }, /the kit build recorded no modules/)
    await refused('a stylesheet that still imports at runtime', (files) => { files.app['app.css'] = `@import url(https://cdn.example/x.css);${STYLE}` }, /a stylesheet still has `@import url\(https:\/\/cdn\.example\/x\.css\)`, which no build resolved/)
    // Records a draft left behind, or made under another configuration than the one pinned now,
    // are never assembled, whatever the configuration files say since.
    await refused('records the draft made', (files) => { files.made.mode = 'draft' }, /the app build's record was made by `notices\.mjs --draft`, which never ships/)
    await refused('records made under another configuration', (files) => { files.made.files = { 'vite.config.ts': sha256(Buffer.from('export default { build: { minify: false } }\n')) } }, /the app build's record was made under another configuration than the inventory pins/)
    await refused("records that don't say what they were built under", (files) => { files.made = undefined }, /the app build's record doesn't say what it was built under/)
    const windows = await synthetic('separators', (files) => {
      const back = (id) => join(files.root, id).replaceAll('/', '\\')
      files.records.app = [back('src/main.tsx'), 'node_modules/react/index.js', back('node_modules/scheduler/index.js').replace(/\\index\.js$/, '/index.js')]
      files.records.kit = [back('src/extensions/kit.ts')]
    })
    expectTrue('13c records with Windows and mixed separators place every file', !windows.error && windows.manifest?.entries.notices.components.map((component) => component.name).join() === 'Inter,react,scheduler', JSON.stringify(windows.error?.problems ?? []))
    await refused('a kit record with no modules', (files) => { files.records.kit = [] }, /the kit build's record doesn't list its entry extensions\/kit\.ts/)
    await refused("a kit record of another build", (files) => { files.records.kit = ['src/main.tsx', 'node_modules/react/index.js'] }, /the kit build's record doesn't list its entry/)
    await refused('an inventory that lists a component twice', (files) => { files.inventory.components.push({ ...files.inventory.components.find((component) => component.name === 'react') }) }, /the inventory lists react more than once/)
    await refused('an unreviewed font beside the others', (files) => { files.app['inter-greek.woff2'] = Buffer.from('greek font bytes') }, /inter-greek\.woff2 isn't a reviewed asset/)
    await refused('a reviewed font with other bytes', (files) => { files.app['inter-latin.woff2'] = Buffer.from('other latin bytes') }, /inter-latin\.woff2 isn't the reviewed file/)
    await refused("a stylesheet banner no recorded module brings in", (files) => { files.app['app.css'] = `${BANNER}\n${STYLE}` }, /the stylesheet carries tailwindcss 4\.3\.5, which no recorded module brings in/)

    // 14. Crate mode: the projection of a clean build passes; each tampering gives its codes.
    const { TAMPERINGS } = await import('./tamper.mjs')
    const crate = fresh('crate')
    for (const [from, to] of [[join(PATHS.shell, 'theme.js'), 'src/http/shell/theme.js'], [join(PATHS.shell, 'schema-prefetch.js'), 'src/http/shell/schema-prefetch.js'], [join(PATHS.shell, 'example.html'), 'src/http/shell/example.html'], [join(clean.root, 'en.json'), 'lang/panel/en.json']]) {
      mkdirSync(dirname(join(crate, to)), { recursive: true })
      cpSync(from, join(crate, to))
    }
    syncCrate(clean.out, crate, clean.manifest)
    const expect = join(clean.out, MANIFEST)
    expectCodes('14 a clean crate', checkCrate(crate, { expect, inventory }), [])
    for (const tampering of TAMPERINGS) {
      const dir = fresh('tampered')
      cpSync(crate, dir, { recursive: true })
      tampering.apply(dir, { previousKit: Buffer.from('export{};') })
      expectCodes(`14 ${tampering.name}`, checkCrate(dir, { expect, inventory }), tampering.codes)
    }
    // 15. URL mode against a server that breaks one thing at a time.
    const { serveDistribution } = await import('./dist-server.mjs')
    const faultless = await serveDistribution(clean.out)
    expectCodes('15 a faithful server', await checkUrl(faultless.origin, expect), [])
    await faultless.close()
    for (const [what, faults, code] of [
      ['a wrong ETag', { etag: `${assetPrefix}/app/app.js` }, 'http.etag'],
      ['a wrong Content-Encoding', { encoding: `${assetPrefix}/app/app.css` }, 'http.encoding'],
      ['testing.js served', { expose: `${assetPrefix}/kit/v1/testing.js` }, 'http.status'],
      ['the prefix directory served', { expose: `${assetPrefix}/` }, 'http.status'],
      ['no Vary on a negotiated file', { vary: `${assetPrefix}/app/app.js` }, 'http.vary'],
      ['the kit without nosniff', { sniff: `${assetPrefix}/kit/v1/kit.js` }, 'http.nosniff'],
    ]) {
      const server = await serveDistribution(clean.out, { faults })
      expectCodes(`15 ${what}`, await checkUrl(server.origin, expect), [code])
      await server.close()
    }
    // The reference server ranks an unlisted identity below any listed coding, as backroom does.
    const { negotiate } = await import('./dist-server.mjs')
    expectTrue('15 identity is the last resort', negotiate('gzip;q=0.5', ['br', 'gzip']) === 'gzip' && negotiate('br;q=0.2, gzip;q=0.1', ['br', 'gzip']) === 'br' && negotiate('', ['br', 'gzip']) === 'identity' && negotiate(undefined, ['br']) === 'identity' && negotiate('br;q=0, gzip;q=0', ['br', 'gzip']) === 'identity' && negotiate('identity;q=0, br;q=0', ['br']) === null)
    const ranked = await serveDistribution(clean.out)
    const answer = await fetch(`${ranked.origin}${assetPrefix}/app/app.js`, { headers: { 'accept-encoding': 'gzip;q=0.5' } })
    await answer.arrayBuffer()
    expectTrue('15 the server sends gzip for gzip;q=0.5', answer.headers.get('content-encoding') === 'gzip', answer.headers.get('content-encoding'))
    await ranked.close()
    // 16. The sync.
    const target = fresh('sync')
    mkdirSync(join(target, 'dist'), { recursive: true })
    writeFileSync(join(target, 'dist/.gitkeep'), '')
    mkdirSync(join(target, 'dist/old'), { recursive: true })
    writeFileSync(join(target, 'dist/old/stale.js'), 'stale')
    syncCrate(clean.out, target, clean.manifest)
    expectCodes('16 the synced crate checks', checkCrate(target, { expect }).filter((problem) => !problem.path.startsWith('embed/')), [])
    expectTrue('16 a file no longer named is pruned, with its directory', !existsSync(join(target, 'dist/old')))
    expectTrue('16 .gitkeep survives', existsSync(join(target, 'dist/.gitkeep')))
    const past = new Date('2020-01-01T00:00:00Z')
    const synced = walk(join(target, 'dist')).map((rel) => join(target, 'dist', rel))
    for (const path of synced) utimesSync(path, past, past)
    syncCrate(clean.out, target, clean.manifest)
    expectTrue('16 a second sync of the same bytes leaves every mtime', synced.every((path) => statSync(path).mtimeMs === past.getTime()))
    flip(join(target, 'dist/app/app.css'))
    utimesSync(join(target, 'dist/app/app.css'), past, past)
    syncCrate(clean.out, target, clean.manifest)
    expectTrue('16 a changed file is rewritten', readFileSync(join(target, 'dist/app/app.css')).equals(readFileSync(join(clean.out, 'public/app/app.css'))) && statSync(join(target, 'dist/app/app.css')).mtimeMs !== past.getTime())
    expectTrue('16 no temporary file is left', !walk(target).some((rel) => rel.endsWith('.tmp')))
    // A linked parent directory pointing outside, and a target that is itself a link to a file outside.
    const outside = fresh('outside')
    mkdirSync(outside, { recursive: true })
    writeFileSync(join(outside, 'kit.js'), 'outside')
    const linkedParent = fresh('linked-parent')
    cpSync(target, linkedParent, { recursive: true })
    rmSync(join(linkedParent, 'dist/kit'), { recursive: true })
    symlinkSync(outside, join(linkedParent, 'dist/kit'))
    expectTrue('16 a linked parent is refused', throwsDist(() => syncCrate(clean.out, linkedParent, clean.manifest)))
    const linkedLeaf = fresh('linked-leaf')
    cpSync(target, linkedLeaf, { recursive: true })
    rmSync(join(linkedLeaf, 'dist/kit/v1/kit.js'))
    symlinkSync(join(outside, 'kit.js'), join(linkedLeaf, 'dist/kit/v1/kit.js'))
    flip(join(linkedLeaf, 'dist/app/app.css'))
    expectTrue('16 a linked target is refused', throwsDist(() => syncCrate(clean.out, linkedLeaf, clean.manifest)))
    expectTrue('16 the file outside is unchanged', readFileSync(join(outside, 'kit.js'), 'utf8') === 'outside')
    expectTrue('16 nothing was written before the refusal', !readFileSync(join(linkedLeaf, 'dist/app/app.css')).equals(readFileSync(join(clean.out, 'public/app/app.css'))))
    // A sync that stops partway keeps the crate's old manifest, which goes last.
    const partway = fresh('partway')
    syncCrate(clean.out, partway, clean.manifest)
    const before = readFileSync(join(partway, 'dist', MANIFEST))
    const other = await synthetic('other', (files) => { files.app['app.css'] = `${STYLE}.z{color:red}` })
    rmSync(join(partway, 'dist/app/app.css'))
    mkdirSync(join(partway, 'dist/app/app.css/blocked'), { recursive: true })
    let stopped = false
    try {
      syncCrate(other.out, partway, other.manifest)
    } catch {
      stopped = true
    }
    expectTrue('16 a sync that stops partway keeps the old manifest', stopped && readFileSync(join(partway, 'dist', MANIFEST)).equals(before))
    // Another sync's temporary file survives the pruning while its process runs; a dead one's doesn't.
    const live = join(target, `dist/app/app.js.${process.ppid}.tmp`)
    const dead = join(target, 'dist/app/app.js.99999999.tmp')
    writeFileSync(live, 'in flight')
    writeFileSync(dead, 'abandoned')
    syncCrate(clean.out, target, clean.manifest)
    expectTrue('16 a running sync keeps its temporary file', existsSync(live))
    expectTrue('16 a dead sync loses its temporary file', !existsSync(dead))
    rmSync(live, { force: true })
    // A build that fails leaves the last good distribution where it was, and no staging behind.
    const kept = fresh('kept')
    cpSync(clean.out, kept, { recursive: true })
    const failed = await synthetic('swap', () => {}, { out: kept, tamper: (manifest) => { manifest.builtAt = 'today' } })
    expectTrue('1 a failed build keeps the last distribution', failed.error && existsSync(join(kept, MANIFEST)) && readFileSync(join(kept, MANIFEST)).equals(readFileSync(join(clean.out, MANIFEST))) && checkDir(kept).length === 0)
    expectTrue('1 a failed build leaves no staging directory', !readdirSync(dirname(kept)).some((name) => name.includes('.staging-')))
    // 17. The checker refuses an option without its value: a trailing `--expect` would otherwise
    // skip the comparison it asks for.
    const { spawnSync } = await import('node:child_process')
    for (const [what, args, said] of [['a trailing --expect', ['--expect'], /--expect needs a value/], ['an unknown option', ['--expcet', MANIFEST], /unknown argument --expcet/]]) {
      const run = spawnSync(process.execPath, [PATHS.checker, '--dir', clean.out, ...args], { encoding: 'utf8' })
      expectTrue(`17 ${what} is a usage error`, run.status === 2 && said.test(run.stderr), `exit ${run.status}: ${run.stderr}`)
    }
    // 18. Real builds record what the bundler resolved, whatever the syntax: each shape below, in
    // the app's pipeline with Tailwind and in Vite's own CSS pipeline, must surface its package
    // against an empty inventory; a library build's dependency (as the kit's) too; and a plugin
    // the record doesn't know, or a worker's own bundle, fails the build itself.
    const fixtures = await fixtureNotices(fresh('fixtures'))
    const SHAPES = [
      ['an unquoted `@import url(..)`', /fixture-css 1\.0\.0 \(MIT\) is bundled but not in the inventory/],
      ["a quoted `@import` through a package's `exports` subpath", /fixture-sub 1\.0\.0 \(MIT\) is bundled but not in the inventory/],
      ['the stylesheet that one imports in turn', /fixture-deep 1\.0\.0 \(MIT\) is bundled but not in the inventory/],
      ['a font inlined with `?inline`', /fixture-font 1\.0\.0 \(MIT\) is bundled but not in the inventory/],
      ['a small SVG inlined under the size limit', /fixture-icons 1\.0\.0 \(MIT\) is bundled but not in the inventory/],
      ['a font the stylesheet adds from its own directory', /extra[^ ]*\.woff2 isn't a reviewed asset/],
    ]
    for (const [pipeline, found] of [['Vite\'s CSS', fixtures.plain], ['Tailwind', fixtures.tailwind]]) {
      for (const [what, pattern] of SHAPES) {
        expectTrue(`18 ${pipeline}: ${what}`, found.problems.some((problem) => pattern.test(problem)), found.problems.join('; ') || 'no problems')
      }
    }
    expectTrue('18 Tailwind: its own stylesheet', fixtures.tailwind.problems.some((problem) => /tailwindcss [0-9.]+ \(MIT\) is bundled but not in the inventory/.test(problem)), fixtures.tailwind.problems.join('; '))
    expectTrue("18 a library build's dependency", fixtures.kit.problems.some((problem) => /fixture-kit-dep 1\.0\.0 \(MIT\) is bundled but not in the inventory/.test(problem)), fixtures.kit.problems.join('; ') || 'no problems')
    expectTrue('18 a plugin the record doesn\'t know fails the build', /the build runs the plugin fixture-inliner/.test(fixtures.unknownPlugin), fixtures.unknownPlugin)
    expectTrue('18 Tailwind: an npm `@plugin` (its rules shipped)', /\.fixture-twplugin/.test(fixtures.tailwindCss) && fixtures.tailwind.problems.some((problem) => /fixture-twplugin 1\.0\.0 \(MIT\) is bundled but not in the inventory/.test(problem)), fixtures.tailwind.problems.join('; '))
    expectTrue('18 Tailwind: an npm `@config` (its theme shipped)', /#123456/.test(fixtures.tailwindCss) && fixtures.tailwind.problems.some((problem) => /fixture-twconfig 1\.0\.0 \(MIT\) is bundled but not in the inventory/.test(problem)), fixtures.tailwind.problems.join('; '))
    expectTrue('18 a plugin handed to the bundler in rolldownOptions fails the build', /hands the bundler the plugin fixture-vendor in rolldownOptions/.test(fixtures.bundlerPlugin), fixtures.bundlerPlugin)
    expectTrue('18 an output plugin in rolldownOptions fails the build', /hands the bundler the plugin fixture-banner in rolldownOptions/.test(fixtures.outputPlugin), fixtures.outputPlugin)
    expectTrue('18 a plugin with only an `intro` hook fails the build', /the build runs the plugin fixture-intro, which isn't one/.test(fixtures.introPlugin), fixtures.introPlugin)
    expectTrue("18 a transform that borrows Vite's prefix fails the build", /the build runs the plugin vite:inject-vendor, which isn't one/.test(fixtures.spoofed), fixtures.spoofed)
    expectTrue("18 a transform that takes a reviewed plugin's exact name fails the build", /the build runs the plugin vite:css-post, which isn't one/.test(fixtures.impostor), fixtures.impostor)
    expectTrue('18 a stylesheet imported `?inline` that keeps an `@import` fails the build', /remote\.css still has an `@import` after the build's CSS pipeline/.test(fixtures.inlineImport), fixtures.inlineImport)
    expectTrue("18 a worker's own bundle fails the build", /is a script the build emitted outside its chunks/.test(fixtures.worker), fixtures.worker)
    expectTrue('18 an output `intro` given as a value fails the build', /output option `intro` adds text/.test(fixtures.introValue), fixtures.introValue)
    expectTrue('18 an output `intro` given as a callback fails the build', /output option `intro` adds text/.test(fixtures.introCallback), fixtures.introCallback)
    expectTrue('18 an output `footer` fails the build', /output option `footer` adds text/.test(fixtures.footer), fixtures.footer)
    expectTrue('18 a worker inlined `?worker&inline`, fed by a worker plugin, fails the build', /worker\.js\?worker&inline is a worker/.test(fixtures.workerInline), fixtures.workerInline)
    expectTrue("18 a local Tailwind `@config` that loads a package fails the build", /tailwind\.config\.cjs, a module outside every package/.test(fixtures.localConfig), fixtures.localConfig)
    expectTrue('18 a discovered postcss.config.mjs fails the build (the pin)', /postcss\.config\.mjs would configure the build/.test(fixtures.postcssConfig), fixtures.postcssConfig)
    expectTrue('18 an edited configuration file fails the build (the pin)', /vite\.config\.ts isn't the file the inventory pinned: .*notices\.mjs --draft/.test(fixtures.editedConfig), fixtures.editedConfig)
    expectTrue('18 a draft interrupted after its build, the edited file put back, leaves a record that is never assembled', fixtures.draftStaged.length === 1 && /made by `notices\.mjs --draft`/.test(fixtures.draftStaged[0]), fixtures.draftStaged.join('; ') || 'no problems')
    expectTrue("18 a production build's record under the pinned configuration may be assembled", fixtures.productionStaged.length === 0, fixtures.productionStaged.join('; '))
    expectTrue("18 Tailwind's loader global is the caller's again after a failed configuration, a failed module and a build", fixtures.loaderKept.join() === 'true,true,true', fixtures.loaderKept.join())
    // 19. The vendored files the inventory hashes keep their bytes in any checkout: a Windows
    // clone (`core.autocrlf=true`) must not turn the fonts' license into CRLF.
    const repo = join(ui, '..')
    const reviewed = readInventory()
    const hashed = [...reviewed.components.filter((component) => component.text).map((component) => component.text), ...Object.values(reviewed.assets ?? {}).filter((entry) => entry.source).map((entry) => entry.source), ...Object.keys(reviewed.build?.files ?? {})]
    expectTrue('19 the inventory names vendored files and the files that configure the build', hashed.length >= 3 + BUILD_FILES.length && BUILD_FILES.every((name) => hashed.includes(name)), hashed.join(', '))
    const checkout = fresh('autocrlf')
    for (const rel of hashed) {
      const path = `ui/${rel}`
      const run = spawnSync('git', ['-c', 'core.autocrlf=true', 'checkout-index', `--prefix=${checkout}/`, '--', path], { cwd: repo, encoding: 'utf8' })
      const blob = spawnSync('git', ['cat-file', 'blob', `:${path}`], { cwd: repo })
      expectTrue(`19 ${path} checks out byte for byte with core.autocrlf=true`, run.status === 0 && blob.status === 0 && readFileSync(join(checkout, path)).equals(blob.stdout), run.stderr || 'the bytes differ')
    }
    // 20. `notices.mjs --draft` drafts from records it checks: complete ones give no problem; a
    // missing or empty record is one; and today's builds, drafted by the CLI itself, need
    // exactly the committed inventory.
    const { runDraft } = await import('./notices.mjs')
    // The draft's builds, here: they stage a synthetic build, which the draft removes again.
    const draftOf = async (label, change) => {
      const root = fresh(label)
      let staged
      const result = runDraft({ build: () => { staged = stage(root, change) }, appStage: join(root, 'app-stage'), staged: [join(root, 'app-stage'), join(root, 'kit-stage'), join(root, 'third-party-stage')], stage: join(root, 'third-party-stage'), inventory: inventoryOf(PACKAGES), inventoryDir: root, modules: join(root, 'node_modules'), own: join(root, 'src'), pin: { dir: root, root, files: [] } })
      return { ...result, cleaned: staged && !existsSync(staged.appStage) && !existsSync(staged.notices.stage) }
    }
    const complete = await draftOf('draft', () => {})
    expectTrue('20 a complete staging drafts without problems, and removes it', complete.status === 0 && complete.cleaned && complete.problems.length === 0 && complete.draft.components.map((component) => component.name).join() === 'Inter,react,scheduler', complete.problems.join('; '))
    const noKit = await draftOf('draft-no-kit', (files) => { delete files.records.kit })
    expectTrue('20 a missing kit record fails the draft', noKit.status === 1 && noKit.problems.some((problem) => /the kit build recorded no modules/.test(problem)), noKit.problems.join('; ') || 'no problems')
    const emptyKit = await draftOf('draft-empty-kit', (files) => { files.records.kit = [] })
    expectTrue('20 an empty kit record fails the draft', emptyKit.status === 1 && emptyKit.problems.some((problem) => /doesn't list its entry/.test(problem)), emptyKit.problems.join('; ') || 'no problems')
    const discovered = await draftOf('draft-babelrc', (files) => { mkdirSync(files.root, { recursive: true }); writeFileSync(join(files.root, '.babelrc'), '{}') })
    expectTrue('20 a configuration file a tool would discover fails the draft too: no review admits it', discovered.status === 1 && discovered.problems.some((problem) => /\.babelrc would configure the build/.test(problem)), discovered.problems.join('; ') || 'no problems')
    const cli = spawnSync(process.execPath, [join(ui, 'scripts/notices.mjs'), '--draft'], { cwd: ui, encoding: 'utf8', maxBuffer: 1 << 26 })
    const canonical = (value) => JSON.stringify(value, (_, item) => (item && typeof item === 'object' && !Array.isArray(item) ? Object.fromEntries(Object.entries(item).sort(([a], [b]) => (a < b ? -1 : 1))) : item))
    let drafted = null
    try { drafted = JSON.parse(cli.stdout) } catch {}
    expectTrue("20 the CLI drafts today's builds as the committed inventory", cli.status === 0 && drafted && canonical(drafted) === canonical(reviewed), `exit ${cli.status}: ${cli.stderr.slice(-2000)}`)
    expectTrue('20 the CLI leaves no staging behind', !['dist-stage', 'kit-stage', 'third-party-stage'].some((dir) => existsSync(join(ui, dir))))
    expectTrue('20 the CLI prints the plugins each build ran', ['app', 'kit', 'kit-testing'].every((label) => new RegExp(`the ${label} build ran .*backroom-record-modules`).test(cli.stderr)), cli.stderr.slice(-2000))
    // 21. The inventory pins what configures the build: today's files pass; a copy of them with an
    // edited `vite.config.ts`, a discovered PostCSS config or a `browserslist` key above `ui/`, a
    // package installed at another version than the lockfile's, or an inventory that doesn't pin
    // them, fails. Each says how to get back to a reviewed state.
    expectTrue("21 today's build configuration is the reviewed one", buildPin().length === 0, buildPin().join('; '))
    const pinCopy = (label, change = () => {}) => {
      const top = fresh(label)
      const dir = join(top, 'ui')
      for (const name of BUILD_FILES) {
        mkdirSync(dirname(join(dir, name)), { recursive: true })
        writeFileSync(join(dir, name), readFileSync(join(ui, name)))
      }
      symlinkSync(join(ui, 'node_modules'), join(dir, 'node_modules'))
      change({ top, dir })
      return buildPin({ inventory: reviewed, dir, root: top })
    }
    expectTrue('21 a copy of the pinned files passes', pinCopy('pin-copy').length === 0, pinCopy('pin-copy-again').join('; '))
    const edited = pinCopy('pin-edited', ({ dir }) => writeFileSync(join(dir, 'vite.config.ts'), `${readFileSync(join(dir, 'vite.config.ts'), 'utf8')}// one more option\n`))
    expectTrue('21 an edited vite.config.ts fails, saying to draft and review again', edited.length === 1 && /vite\.config\.ts isn't the file the inventory pinned: .*rerun `node ui\/scripts\/notices\.mjs --draft`/.test(edited[0]), edited.join('; '))
    const postcss = pinCopy('pin-postcss', ({ top }) => writeFileSync(join(top, 'postcss.config.mjs'), 'export default { plugins: [] }\n'))
    expectTrue('21 a postcss.config.mjs above ui/ fails', postcss.length === 1 && /^postcss\.config\.mjs would configure the build/.test(postcss[0]), postcss.join('; '))
    const local = pinCopy('pin-local', ({ dir }) => writeFileSync(join(dir, '.postcssrc.json'), '{}'))
    expectTrue('21 a .postcssrc.json in ui/ fails', local.length === 1 && /^ui\/\.postcssrc\.json would configure the build/.test(local[0]), local.join('; '))
    const browsers = pinCopy('pin-browserslist', ({ top }) => writeFileSync(join(top, 'package.json'), '{"browserslist": ["defaults"]}'))
    expectTrue('21 a browserslist key in a package.json above ui/ fails', browsers.length === 1 && /^package\.json has a `browserslist` key/.test(browsers[0]), browsers.join('; '))
    const lockRoot = fresh('pin-lock')
    mkdirSync(join(lockRoot, 'node_modules', 'fixture-tool'), { recursive: true })
    const lockfile = JSON.stringify({ lockfileVersion: 3, packages: { '': {}, 'node_modules/fixture-tool': { version: '6.3.1' }, 'node_modules/fixture-optional': { version: '1.0.0', optional: true } } })
    writeFileSync(join(lockRoot, 'package-lock.json'), lockfile)
    writeFileSync(join(lockRoot, 'node_modules', 'fixture-tool', 'package.json'), '{"name":"fixture-tool","version":"6.3.0"}')
    const downgraded = buildPin({ inventory: { build: { files: { 'package-lock.json': sha256(Buffer.from(lockfile)) }, absent: DISCOVERED } }, dir: lockRoot, root: lockRoot, files: ['package-lock.json'] })
    expectTrue('21 a tool installed at another version than the lockfile pins fails (a plugin downgraded with identical source too)', downgraded.length === 1 && /node_modules\/fixture-tool is 6\.3\.0, but package-lock\.json pins 6\.3\.1/.test(downgraded[0]), downgraded.join('; '))
    // Every installed package, nested ones included, is the lockfile's: a newer copy of a locked
    // tool nested under another package (the top-level one intact) is one it doesn't list, and a
    // nested one it lists must have its version.
    const nestRoot = fresh('pin-nested')
    const installs = { 'fixture-tool': '1.3.4', 'fixture-host': '1.0.0', 'fixture-host/node_modules/fixture-tool': '1.4.0', '@fixture/scoped': '1.0.0', '@fixture/scoped/node_modules/fixture-other': '2.1.0' }
    for (const [path, version] of Object.entries(installs)) {
      mkdirSync(join(nestRoot, 'node_modules', path), { recursive: true })
      writeFileSync(join(nestRoot, 'node_modules', path, 'package.json'), JSON.stringify({ name: path.split('/node_modules/').pop(), version }))
    }
    const nestLock = JSON.stringify({ lockfileVersion: 3, packages: { '': {}, 'node_modules/fixture-tool': { version: '1.3.4' }, 'node_modules/fixture-host': { version: '1.0.0' }, 'node_modules/@fixture/scoped': { version: '1.0.0' }, 'node_modules/@fixture/scoped/node_modules/fixture-other': { version: '2.0.0' } } })
    writeFileSync(join(nestRoot, 'package-lock.json'), nestLock)
    const nested = buildPin({ inventory: { build: { files: { 'package-lock.json': sha256(Buffer.from(nestLock)) }, absent: DISCOVERED } }, dir: nestRoot, root: nestRoot, files: ['package-lock.json'] })
    expectTrue('21 a nested install the lockfile doesn\'t list fails (a newer tool under another package)', nested.some((problem) => /^node_modules\/fixture-host\/node_modules\/fixture-tool \(1\.4\.0\) is installed, but package-lock\.json doesn't list it/.test(problem)), nested.join('; '))
    expectTrue('21 a nested install at another version than the lockfile pins fails (in a scope too)', nested.some((problem) => /^node_modules\/@fixture\/scoped\/node_modules\/fixture-other is 2\.1\.0, but package-lock\.json pins 2\.0\.0/.test(problem)) && nested.length === 2, nested.join('; '))
    // The kit's declarations are built with tsconfig.kit.json: it is pinned too.
    const kitConfig = pinCopy('pin-kit-tsconfig', ({ dir }) => writeFileSync(join(dir, 'tsconfig.kit.json'), readFileSync(join(ui, 'tsconfig.kit.json'), 'utf8').replace('"compilerOptions": {', '"compilerOptions": {\n    "removeComments": true,')))
    expectTrue('21 an edited tsconfig.kit.json fails', kitConfig.length === 1 && /tsconfig\.kit\.json isn't the file the inventory pinned/.test(kitConfig[0]), kitConfig.join('; '))
    // The reference build the plugins' fingerprints come from discovers nothing either: an
    // unreadable `.env.production` in its root is never read.
    const { reviewedFingerprints } = await import('./notices.mjs')
    const envRoot = fresh('reference-env')
    mkdirSync(envRoot, { recursive: true })
    writeFileSync(join(envRoot, '.env.production'), 'VITE_X=1\n', { mode: 0o000 })
    const reference = await reviewedFingerprints(envRoot).then((found) => `${found.size} fingerprints`, (error) => `failed: ${error.message}`)
    expectTrue('21 the reference build reads no .env file', /^\d+ fingerprints$/.test(reference), reference)
    const unpinned = buildPin({ inventory: { components: [] } })
    expectTrue('21 an inventory that pins no build configuration fails', unpinned.some((problem) => /pins no build configuration/.test(problem)), unpinned.join('; '))
    const shortList = buildPin({ inventory: { ...reviewed, build: { ...reviewed.build, absent: reviewed.build.absent.filter((name) => name !== 'postcss.config.*') } } })
    expectTrue("21 an inventory whose build.absent leaves a file out fails", shortList.some((problem) => /build\.absent doesn't list every file/.test(problem)), shortList.join('; '))
  } catch (error) {
    if (error !== NO_CLEAN_BUILD) throw error
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
  if (failures.length) {
    console.error(`dist self-test: ${failures.length} of ${cases} checks failed:\n  ${failures.join('\n  ')}`)
    return 1
  }
  console.log(`dist self-test: ${cases} checks passed`)
  return 0
}

/**
 * Production builds under `root`, each recording its modules as the real builds do: the same app
 * through Vite's CSS pipeline and through Tailwind's, a small library, and two builds that must
 * fail (an unknown plugin, a worker). Returns each build's notices against an empty inventory, and
 * the two failures' messages.
 */
async function fixtureNotices(root) {
  const { build: viteBuild } = await import('vite')
  const { default: tailwindcss } = await import('@tailwindcss/vite')
  const { recordModules, notices: noticesFor, DISCOVERED: absent, stagedUnder } = await import('./notices.mjs')
  const modules = join(root, 'node_modules')
  const write = (path, bytes) => {
    mkdirSync(dirname(join(root, path)), { recursive: true })
    writeFileSync(join(root, path), bytes)
  }
  const pkg = (name, files, extra = {}) => {
    write(`node_modules/${name}/package.json`, JSON.stringify({ name, version: '1.0.0', license: 'MIT', ...extra }))
    write(`node_modules/${name}/LICENSE`, `The MIT License (${name})`)
    for (const [file, bytes] of Object.entries(files)) write(`node_modules/${name}/${file}`, bytes)
  }
  pkg('fixture-css', { 'style.css': '.fixture-css{color:red}\n' })
  // Its stylesheet only through an `exports` subpath, and that one imports another package's.
  pkg('fixture-sub', { 'theme/index.css': '@import "fixture-deep/base.css";\n.fixture-sub{color:green}\n' }, { exports: { './theme': { style: './theme/index.css', default: './theme/index.css' } } })
  pkg('fixture-deep', { 'base.css': '.fixture-deep{color:blue}\n' })
  pkg('fixture-font', { 'brand.ttf': Buffer.alloc(20000, 7) })
  pkg('fixture-icons', { 'icon.svg': '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>' })
  pkg('fixture-kit-dep', { 'index.js': 'export const dep = () => 1\n' }, { type: 'module', main: 'index.js' })
  // An npm Tailwind plugin and an npm Tailwind config, each adding rules of its own.
  pkg('fixture-twplugin', { 'index.js': "module.exports = { handler: ({ addBase }) => addBase({ '.fixture-twplugin': { color: 'rebeccapurple' } }) }\n" }, { main: 'index.js' })
  pkg('fixture-twconfig', { 'index.js': "module.exports = { theme: { extend: { colors: { fixturebrand: '#123456' } } } }\n" }, { main: 'index.js' })
  pkg('fixture-vendor', { 'index.js': 'export const vendor = "fixture-vendor code"\n' }, { type: 'module', main: 'index.js' })
  symlinkSync(join(ui, 'node_modules', 'tailwindcss'), join(modules, 'tailwindcss'))
  // Imports first (one after a rule is dropped, not bundled), then the rules.
  const imports = ['@import url(fixture-css/style.css);', '@import "fixture-sub/theme";'].join('\n')
  const rules = [
    '.brand{background:url("../node_modules/fixture-font/brand.ttf?inline")}',
    '.icon{background:url("../node_modules/fixture-icons/icon.svg")}',
    '@font-face{font-family:x;src:url("./extra.woff2") format("woff2")}',
    'body{font-family:x}',
  ].join('\n')
  write('src/plain.css', `${imports}\n${rules}\n`)
  write('src/tailwind.css', `${imports}\n@import "tailwindcss" source(".");\n@plugin "fixture-twplugin";\n@config "fixture-twconfig";\n@source inline("bg-fixturebrand");\n${rules}\n`)
  // A stylesheet a script imports as a string, keeping an import for the browser.
  write('src/remote.css', '@import url(https://cdn.example/remote.css);\n.remote{color:red}\n')
  write('src/inline.js', "import css from './remote.css?inline'\nconst style = document.createElement('style')\nstyle.textContent = css\ndocument.head.append(style)\n")
  write('src/plain.js', "import './plain.css'\nconsole.log('app')\n")
  write('src/tailwind.js', "import './tailwind.css'\nconsole.log('app')\n")
  // Over the inlining limit, so it is emitted as a file of its own.
  write('src/extra.woff2', Buffer.alloc(8192, 1))
  write('src/kit.js', "import { dep } from 'fixture-kit-dep'\nexport const k = dep()\n")
  write('src/worker.js', "self.onmessage = () => self.postMessage(1)\n")
  write('src/spawn.js', "new Worker(new URL('./worker.js', import.meta.url), { type: 'module' })\n")
  // A worker inlined as a string, whose own build a worker plugin feeds a package's code.
  write('src/inline-worker.js', "import Spawn from './worker.js?worker&inline'\nnew Spawn()\n")
  // A Tailwind config of the app's own, which loads a package in Node, out of every record's sight.
  write('src/tailwind.config.cjs', "const plugin = require('fixture-twplugin')\nmodule.exports = { plugins: [plugin] }\n")
  write('src/local-config.css', '@import "tailwindcss" source(".");\n@config "./tailwind.config.cjs";\n')
  write('src/local-config.js', "import './local-config.css'\nconsole.log('app')\n")
  write('src/broken.js', 'export const = ;\n')
  // The fixture's own configuration file, pinned as the real build pins `ui/vite.config.ts`.
  const config = 'export default {}\n'
  write('vite.config.ts', config)
  const pin = { inventory: { build: { files: { 'vite.config.ts': sha256(Buffer.from(config)) }, absent } }, dir: root, root, files: ['vite.config.ts'] }
  const stage = join(root, 'third-party-stage')
  const app = (label, input, plugins = [], extra = {}, rolldown = {}) => viteBuild({ configFile: false, root, logLevel: 'silent', plugins: [...plugins, recordModules(label, { stage, pin })], build: { outDir: join(root, `out-${label}`), emptyOutDir: true, rolldownOptions: { input: join(root, 'src', input), ...rolldown } }, ...extra })
  const lib = (label, entry, plugins = []) => viteBuild({ configFile: false, root, logLevel: 'silent', plugins: [...plugins, recordModules(label, { stage, pin })], build: { outDir: join(root, `out-${label}`), lib: { entry: join(root, 'src', entry), formats: ['es'], fileName: () => `${label}.js` } } })
  await app('plain', 'plain.js')
  await app('tailwind', 'tailwind.js', [tailwindcss()])
  await lib('kit', 'kit.js')
  const failure = (run) => run.then(() => 'it built', (error) => String(error?.message ?? error))
  const inliner = { name: 'fixture-inliner', transform: (code) => code }
  const unknownPlugin = await failure(app('unknown', 'plain.js', [inliner]))
  const worker = await failure(app('worker', 'spawn.js', [], { worker: { format: 'es' } }))
  // Plugins that would put a package's code into the bundle without reporting it: handed to the
  // bundler directly (as an input or an output plugin), adding it through `intro` only, and an
  // unreviewed transform that borrows a Vite plugin's name.
  const vendor = "import { vendor } from 'fixture-vendor'; console.log(vendor);"
  const inject = (code, id) => (id.endsWith('plain.js') ? `${vendor}\n${code}` : null)
  const bundlerPlugin = await failure(app('bundler-plugin', 'plain.js', [], {}, { plugins: [{ name: 'fixture-vendor', transform: inject }] }))
  const outputPlugin = await failure(app('output-plugin', 'plain.js', [], {}, { output: { plugins: [{ name: 'fixture-banner', renderChunk: (code) => `/* fixture-vendor */${code}` }] } }))
  const introPlugin = await failure(app('intro-plugin', 'plain.js', [{ name: 'fixture-intro', intro: () => 'var vendor = "fixture-vendor code";' }]))
  const spoofed = await failure(app('spoofed', 'plain.js', [{ name: 'vite:inject-vendor', transform: inject }]))
  const impostor = await failure(app('impostor', 'plain.js', [{ name: 'vite:css-post', transform: inject }]))
  const inlineImport = await failure(app('inline-import', 'inline.js'))
  // The shapes a configuration could still add content through: an output option's text (as a
  // value or a callback), a worker inlined with a worker plugin of its own, and a local Tailwind
  // config. Each is refused in code, whatever file configures it.
  const introValue = await failure(app('intro-value', 'plain.js', [], {}, { output: { intro: 'var vendor = "fixture-vendor code";' } }))
  const introCallback = await failure(app('intro-callback', 'plain.js', [], {}, { output: { intro: () => 'var vendor = "fixture-vendor code";' } }))
  const footer = await failure(app('footer', 'plain.js', [], {}, { output: { footer: '/* fixture-vendor */' } }))
  const workerInline = await failure(app('worker-inline', 'inline-worker.js', [], { worker: { plugins: () => [{ name: 'fixture-worker-vendor', transform: (code, id) => (id.endsWith('worker.js') ? `${vendor}\n${code}` : null) }] } }))
  const localConfig = await failure(app('local-config', 'local-config.js', [tailwindcss()]))
  // What the pin catches: a PostCSS config Vite discovers (its plugin adds a package's
  // stylesheet), and an edit to the pinned configuration file.
  write('postcss.config.mjs', `import { readFileSync } from 'node:fs'\nexport default { plugins: [{ postcssPlugin: 'fixture-postcss', Once(css) { css.append(readFileSync(${JSON.stringify(join(modules, 'fixture-css', 'style.css'))}, 'utf8')) } }] }\n`)
  const postcssConfig = await failure(app('postcss-config', 'plain.js'))
  rmSync(join(root, 'postcss.config.mjs'))
  write('vite.config.ts', `${config}// one more option\n`)
  const editedConfig = await failure(app('edited-config', 'plain.js'))
  // A draft's build under the edited file, interrupted there: the file is put back, and its
  // record must still never be assembled.
  process.env.BACKROOM_NOTICES_DRAFT = '1'
  try {
    await app('draft-edited', 'plain.js')
  } finally {
    delete process.env.BACKROOM_NOTICES_DRAFT
  }
  write('vite.config.ts', config)
  // Tailwind's loader global is the build's only while it runs: after a library build that fails
  // (in its configuration, in a module) and after one that succeeds, the caller's is back.
  const sentinel = async () => undefined
  const callers = globalThis.__tw_load
  globalThis.__tw_load = sentinel
  const loaderKept = []
  // It fails a moment later than the other `configResolved` hooks (Vite runs them together), so
  // the record's has run by then, and before any build hook.
  const thrower = { name: 'fixture-config-fails', async configResolved() { await new Promise((done) => setTimeout(done, 50)); throw new Error('fixture configuration fails') } }
  await failure(lib('fails-configuring', 'kit.js', [thrower]))
  loaderKept.push(globalThis.__tw_load === sentinel)
  await failure(lib('fails-parsing', 'broken.js'))
  loaderKept.push(globalThis.__tw_load === sentinel)
  await lib('after-failures', 'kit.js')
  loaderKept.push(globalThis.__tw_load === sentinel)
  globalThis.__tw_load = callers
  const records = (label) => JSON.parse(readFileSync(join(stage, `${label}.json`), 'utf8'))
  const draftStaged = stagedUnder({ records: { app: records('draft-edited') }, inventory: pin.inventory })
  const productionStaged = stagedUnder({ records: { app: records('plain') }, inventory: pin.inventory })
  const of = (label, entry) => {
    const out = existsSync(join(root, `out-${label}`)) ? walk(join(root, `out-${label}`)) : []
    return noticesFor({
      records: { app: records(label) },
      stylesheets: out.filter((name) => name.endsWith('.css')).map((name) => readFileSync(join(root, `out-${label}`, name), 'utf8')),
      assets: out.filter((name) => !/\.(js|css|html)$/.test(name)).map((name) => ({ name: name.split('/').pop(), bytes: readFileSync(join(root, `out-${label}`, name)) })),
      inventory: { components: [], assets: {} },
      inventoryDir: root,
      modules,
      own: join(root, 'src'),
      entries: { app: entry },
    })
  }
  return { plain: of('plain', 'plain.js'), tailwind: of('tailwind', 'tailwind.js'), kit: of('kit', 'kit.js'), unknownPlugin, worker, bundlerPlugin, outputPlugin, introPlugin, spoofed, impostor, inlineImport, introValue, introCallback, footer, workerInline, localConfig, postcssConfig, editedConfig, draftStaged, productionStaged, loaderKept, tailwindCss: walk(join(root, 'out-tailwind')).filter((name) => name.endsWith('.css')).map((name) => readFileSync(join(root, 'out-tailwind', name), 'utf8')).join('') }
}

const NO_CLEAN_BUILD = Symbol('no clean build')

function throwsDist(action) {
  try {
    action()
    return false
  } catch (error) {
    return error instanceof DistError
  }
}

if (fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    if (process.argv.includes('--self-test')) process.exit(await selfTest())
    await build()
  } catch (error) {
    console.error(`dist: ${error.message}`)
    process.exit(1)
  }
}
