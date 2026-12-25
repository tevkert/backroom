// The third-party notices of the browser distribution, from what the builds actually bundled,
// held to a reviewed inventory (`ui/third-party.json`).
//
// Each production build records what went into it: `recordModules(label)` is a Vite plugin that
// writes `third-party-stage/<label>.json` with the module ids of every chunk, and every file a
// plugin reported reading while it transformed them (`addWatchFile`). That second list is what
// the bundler resolved, not what a scanner guesses: the stylesheets Tailwind and Vite's CSS
// pipeline inlined, through any `@import` syntax or package `exports`, and the files a `url()`
// named, whether emitted or inlined. The app's build and each of the kit's builds record
// themselves. `scripts/dist.mjs` then calls `notices(..)`, which fails closed: every recorded file
// is backroom's own (under `ui/src`), a reviewed file of a vendored directory, or part of an npm
// package; every public file that isn't code is a reviewed asset; and the components found that
// way must be exactly the inventory's, each with the license text whose SHA-256 the inventory
// records. Anything it can't place fails the build, as does a plugin the collector doesn't know
// (it could read files without reporting them), a worker or a script the build emits outside its
// chunks (a worker's own bundle, whose modules no record lists), an output option that adds text
// to the chunks, and a Tailwind module outside every package.
//
// The builds' configuration is reviewed with the inventory, rather than each of its options:
// the inventory pins the SHA-256 of the files that configure the builds (`BUILD_FILES`), every
// installed package (nested ones too) must be one the lockfile lists, at its version, and the
// build fails while a configuration file a tool would discover on its own (`DISCOVERED`) is in
// `ui/` or above it. After changing one, `--draft` pins the files anew. Each record says whether
// the draft or a production build made it, and under which files' hashes; only a production
// build's, under the pinned ones, is assembled (`stagedUnder`).
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { bannersOf } from './dist-check.mjs'

const ui = fileURLToPath(new URL('..', import.meta.url))

/** Where the builds record their modules, and where the inventory and backroom's sources are. */
export const NOTICE_PATHS = {
  stage: join(ui, 'third-party-stage'),
  inventory: join(ui, 'third-party.json'),
  modules: join(ui, 'node_modules'),
  // backroom's own sources: the SPA's, and the server's English catalog it bundles. The first
  // holds each build's entry.
  own: [join(ui, 'src'), join(ui, '..', 'crates', 'backroom', 'lang')],
}

/**
 * The builds that must have recorded their modules, each with its entry module (below the first
 * of `own`): a
 * record that doesn't list its entry is a record of some other build, or of none.
 */
export const RECORDS = { app: 'main.tsx', kit: 'extensions/kit.ts', 'kit-testing': 'extensions/kit-testing.ts' }

/**
 * The files that configure the builds, below `ui/`: the inventory pins each one's SHA-256
 * (`build.files`), so a change to any of them (a plugin, an option, a dependency's version, a
 * TypeScript setting the transform or the kit's declarations read) waits for the same review as a
 * new dependency.
 */
export const BUILD_FILES = ['package-lock.json', 'package.json', 'scripts/kit.mjs', 'tsconfig.json', 'tsconfig.kit.json', 'vite.config.ts']

/**
 * What the build's tools would take configuration from if it appeared, in `ui/` or a directory
 * above it up to the repository's root: Vite's config file, a PostCSS config (Vite searches
 * `ui/` up to its workspace root unless the config sets `css.postcss` inline, as backroom's
 * does), and Tailwind's, Babel's and browserslist's, which the installed versions don't read but
 * an upgrade could. `package.json#key` is a key of a `package.json`. The inventory lists them
 * (`build.absent`) and the build fails while any is there: no review can make a discovered file
 * part of the build, only the pinned files.
 */
export const DISCOVERED = ['vite.config.*', 'postcss.config.*', '.postcssrc', '.postcssrc.*', 'tailwind.config.*', 'babel.config.*', '.babelrc', '.babelrc.*', '.browserslistrc', 'browserslist', 'package.json#postcss', 'package.json#browserslist', 'package.json#babel']

/** What to do after a pinned file changed. */
const REDRAFT = 'rerun `node ui/scripts/notices.mjs --draft`, review the plugins and the inventory it prints, and commit the inventory'

/**
 * Whether the build's configuration is the reviewed one: a list of problems, empty when it is.
 * Each of `files` (below `dir`) has the SHA-256 the inventory pins, unless `hashes` is false (the
 * draft, which pins them anew); every package installed below `dir` is the version the pinned
 * lockfile names; and nothing in `DISCOVERED` (or the inventory's `build.absent`) is in `dir` or a
 * directory above it, up to `root`.
 */
export function buildPin({ inventory = NOTICE_PATHS.inventory, dir = ui, root = join(ui, '..'), files = BUILD_FILES, hashes = true } = {}) {
  const problems = []
  const reviewed = typeof inventory === 'string' ? readInventory(inventory) : inventory
  const pinned = reviewed.build?.files
  const absent = reviewed.build?.absent ?? []
  if (hashes) {
    if (!pinned) problems.push(`the inventory pins no build configuration: ${REDRAFT}`)
    else {
      const changed = []
      for (const name of files) {
        const path = join(dir, name)
        if (!existsSync(path)) problems.push(`${name}, which configures the build, is missing`)
        else if (pinned[name] !== sha256(readFileSync(path))) changed.push(`${name} ${pinned[name] ? "isn't the file the inventory pinned" : "isn't pinned in the inventory"}`)
      }
      if (changed.length) problems.push(`${changed.join(', ')}: the build's configuration changed since its notices were reviewed; ${REDRAFT}`)
      if (DISCOVERED.some((pattern) => !absent.includes(pattern))) problems.push(`the inventory's build.absent doesn't list every file the build refuses: ${REDRAFT}`)
    }
  }
  // The lockfile pins each tool's exact version and place: every package installed, at any
  // depth, is one it lists, at that version, and none it lists is missing.
  const lock = join(dir, 'package-lock.json')
  if (files.includes('package-lock.json') && existsSync(lock)) {
    const locked = JSON.parse(readFileSync(lock, 'utf8')).packages ?? {}
    const installed = installedPackages(dir)
    for (const key of installed) {
      const entry = locked[key]
      const version = JSON.parse(readFileSync(join(dir, key, 'package.json'), 'utf8')).version
      if (!entry) problems.push(`${key} (${version}) is installed, but package-lock.json doesn't list it: run \`npm ci\``)
      else if (!entry.link && version !== entry.version) problems.push(`${key} is ${version}, but package-lock.json pins ${entry.version}: run \`npm ci\``)
    }
    for (const [key, entry] of Object.entries(locked)) {
      if (key.startsWith('node_modules/') || key.includes('/node_modules/')) {
        if (!installed.has(key) && !entry.optional) problems.push(`${key} isn't installed, though package-lock.json pins it: run \`npm ci\``)
      }
    }
  }
  // Nothing configures the build that isn't pinned.
  const patterns = [...new Set([...DISCOVERED, ...absent])]
  const names = patterns.filter((pattern) => !pattern.includes('#')).map((pattern) => new RegExp(`^${pattern.replaceAll('.', '\\.').replaceAll('*', '.*')}$`))
  const keys = patterns.filter((pattern) => pattern.startsWith('package.json#')).map((pattern) => pattern.slice('package.json#'.length))
  const isPinned = (path) => files.some((name) => resolve(dir, name) === path)
  for (const at of ancestors(dir, root)) {
    const shown = (name) => slashed(relative(root, join(at, name)) || name)
    for (const name of existsSync(at) ? readdirSync(at) : []) {
      if (names.some((pattern) => pattern.test(name)) && !isPinned(join(at, name))) problems.push(`${shown(name)} would configure the build (a tool finds it on its own): the builds take their configuration only from the files the inventory pins, so remove it`)
    }
    const pkg = join(at, 'package.json')
    if (!existsSync(pkg)) continue
    let manifest = {}
    try { manifest = JSON.parse(readFileSync(pkg, 'utf8')) } catch { problems.push(`${shown('package.json')} isn't JSON`) }
    for (const key of keys) if (manifest && Object.hasOwn(manifest, key)) problems.push(`${shown('package.json')} has a \`${key}\` key, which would configure the build: remove it`)
  }
  return problems
}

/**
 * Every package installed below `dir`, at any depth, as the lockfile names it
 * (`node_modules/vite/node_modules/rolldown`): each directory of a `node_modules` (or of a scope
 * in one) that has a `package.json`, and the `node_modules` inside it in turn.
 */
function installedPackages(dir) {
  const found = new Set()
  const visit = (modules) => {
    if (!existsSync(join(dir, modules))) return
    for (const name of readdirSync(join(dir, modules))) {
      if (name.startsWith('.')) continue
      const names = name.startsWith('@') ? readdirSync(join(dir, modules, name)).map((inner) => `${name}/${inner}`) : [name]
      for (const one of names) {
        const key = `${modules}/${one}`
        if (!existsSync(join(dir, key, 'package.json'))) continue
        found.add(key)
        visit(`${key}/node_modules`)
      }
    }
  }
  visit('node_modules')
  return found
}

/** `dir` and each directory above it up to `root` (just `dir` when it isn't below `root`). */
function ancestors(dir, root) {
  const found = [resolve(dir)]
  const top = resolve(root)
  if (found[0] !== top && !found[0].startsWith(`${top}${sep}`)) return found
  while (found.at(-1) !== top) found.push(dirname(found.at(-1)))
  return found
}

/** The code the bundler writes into chunks itself, by its virtual module id, and whose it is. */
const VIRTUAL = {
  '\0vite/preload-helper.js': 'vite',
  '\0rolldown/runtime.js': 'rolldown',
}

/**
 * Marks backroom's own plugins: a module-private symbol, so only code that imports this module can
 * claim a plugin is backroom's (a package can't, whatever it names its plugin).
 */
const BACKROOM_PLUGIN = Symbol('backroom plugin')

/** Marks `plugin` (or each of an array of them) as one of backroom's own, reviewed with this record. */
export function backroomPlugin(plugin) {
  for (const one of [plugin].flat()) Object.defineProperty(one, BACKROOM_PLUGIN, { value: true })
  return plugin
}

/** A plugin's keys that describe it rather than run in the build. */
const PLUGIN_META = new Set(['name', 'enforce', 'apply', 'api', 'version', 'meta'])

/**
 * A plugin's fingerprint: its name and each hook's source text (or value). Two plugins made by the
 * same code have the same one; a plugin that only borrows a reviewed name doesn't.
 */
function fingerprint(plugin) {
  const hooks = Object.keys(plugin).filter((key) => !PLUGIN_META.has(key)).sort().map((key) => {
    const value = plugin[key]
    const handler = typeof value === 'function' ? value : value?.handler
    return `${key}:${typeof handler === 'function' ? Function.prototype.toString.call(handler) : JSON.stringify(value)}`
  })
  return [plugin.name, ...hooks].join('\n')
}

/**
 * The fingerprints of the plugins a recorded build may run besides backroom's own: Vite's (for an
 * app and for a library build), React's and Tailwind's, as their installed versions make them.
 * Any other plugin could put a file's content into the bundle without reporting it.
 */
const reviewedPlugins = new Map()
export async function reviewedFingerprints(root = ui) {
  if (!reviewedPlugins.has(root)) {
    reviewedPlugins.set(root, (async () => {
      const [{ resolveConfig }, { default: react }, { default: tailwindcss }] = await Promise.all([import('vite'), import('@vitejs/plugin-react'), import('@tailwindcss/vite')])
      const found = new Set()
      for (const build of [{}, { lib: { entry: join(ui, 'src', RECORDS.kit), formats: ['es'] } }]) {
        // As the builds configure it: nothing discovered (no `.env` file, no PostCSS config).
        const config = await resolveConfig({ configFile: false, root, logLevel: 'silent', envDir: false, css: { postcss: { plugins: [] } }, plugins: [react(), tailwindcss()], build }, 'build', 'production', 'production')
        for (const plugin of config.plugins) found.add(fingerprint(plugin))
      }
      return found
    })())
  }
  return reviewedPlugins.get(root)
}

/** The plugins `options` (a build's `rolldownOptions`, or one of its outputs) adds, flattened. */
const rolldownPlugins = (options) => [options?.plugins, ...[options?.output].flat().map((output) => output?.plugins)].flat(Infinity).filter(Boolean)

/** The hooks during which a plugin may read and report a file: every one the build phase runs. */
const HOOKS = ['buildStart', 'resolveId', 'load', 'transform', 'moduleParsed', 'buildEnd', 'renderStart', 'banner', 'footer', 'intro', 'outro', 'renderDynamicImport', 'resolveFileUrl', 'resolveImportMeta', 'renderChunk', 'augmentChunkHash', 'generateBundle', 'writeBundle', 'closeBundle']

/** A stylesheet module, in any of the languages Vite compiles to CSS. */
const STYLESHEET = /\.(css|less|sass|scss|styl|stylus|pcss|postcss|sss)(\?|$)/

/**
 * Where a package's own license text ends, when its file goes on with the licenses of what the
 * package bundles for its own tooling: the helper Vite writes into a chunk is Vite's own code.
 */
const OWN_LICENSE_ENDS = { vite: '# Licenses of bundled dependencies' }

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')

/**
 * A filesystem path with forward slashes: Vite writes ids that way on every platform, Node's own
 * paths on Windows don't, and a record may hold both.
 */
const slashed = (path) => path.replaceAll('\\', '/')

/** The package directory a (slashed) file belongs to: below the last `node_modules`, with its scope. */
function packageDirOf(file) {
  const at = file.lastIndexOf('/node_modules/')
  if (at === -1) return null
  const rest = file.slice(at + '/node_modules/'.length).split('/')
  return [file.slice(0, at), 'node_modules', ...(rest[0].startsWith('@') ? rest.slice(0, 2) : rest.slice(0, 1))].join('/')
}

/** Whether the (slashed) `path` is `dir` or below it. */
const within = (path, dir) => path === dir || path.startsWith(`${dir}/`)

/** Options of a bundler output that add text to every chunk, as a value or a callback. */
const OUTPUT_TEXT = ['banner', 'footer', 'intro', 'outro', 'postBanner', 'postFooter']

/** A module id that asks Vite for a worker: its own bundle, which no record lists. */
const WORKER = /[?&](worker|sharedworker|worker_file)(?=[&=]|$)/

/**
 * The Vite plugin a production build runs: records the modules of `label`'s chunks and every file
 * a plugin reported reading, in `third-party-stage/<label>.json`, with the plugins the build ran.
 * With `clear` (the build that runs first) it empties the stage, so no record of an earlier build
 * stands in for a missing one. The build fails at once unless its configuration is the reviewed
 * one (`buildPin(pin)`); `BACKROOM_NOTICES_DRAFT=1`, which only the draft sets, skips the pinned
 * hashes (`scripts/dist.mjs` checks them again before it assembles anything).
 */
export function recordModules(label, { stage = NOTICE_PATHS.stage, clear = false, pin = {} } = {}) {
  const reported = new Set()
  const problems = []
  let root = process.cwd()
  let plugins = []
  let made = null
  let previousLoader
  let installed = false
  const record = (file) => reported.add(file)
  // Tailwind loads the modules `@plugin` and `@config` name itself, without reporting them; its
  // loader asks this global first, with the module's resolved URL. It is set only while this
  // build runs, and put back however the build ends.
  const loader = async (href) => {
    if (!href.startsWith('file:')) problems.push(`Tailwind loaded ${href}, which isn't a file the build can place`)
    else {
      const file = fileURLToPath(href.split('?')[0])
      // A module of backroom's own would run in Node and could read any file without reporting
      // it; backroom has none, and a package's is reviewed with its package.
      if (!slashed(file).includes('/node_modules/')) problems.push(`Tailwind loaded ${file}, a module outside every package: a local \`@plugin\` or \`@config\` runs code that can put files into the stylesheet without reporting them`)
      record(file)
    }
    return typeof previousLoader === 'function' ? previousLoader(href) : undefined
  }
  const restore = () => {
    if (!installed) return
    globalThis.__tw_load = previousLoader
    installed = false
  }
  return backroomPlugin({
    name: 'backroom-record-modules',
    apply: 'build',
    enforce: 'post',
    async configResolved(config) {
      root = config.root
      plugins = config.plugins.map((plugin) => plugin.name)
      const draft = process.env.BACKROOM_NOTICES_DRAFT === '1'
      const pinned = buildPin({ ...pin, hashes: pin.hashes ?? !draft })
      if (pinned.length) throw new Error(`third-party notices: ${pinned.join('; ')}`)
      // What the record was made under: the draft's or a production build, and the configuration
      // files' hashes then, so a record outlives neither a draft nor an edit undone since.
      made = { mode: draft ? 'draft' : 'production', files: configurationHashes(pin) }
      const reviewed = await reviewedFingerprints()
      // Only reviewed plugins run: an unknown one could bring in a file without reporting it,
      // through any hook, whatever it is named.
      for (const plugin of config.plugins) {
        if (!plugin[BACKROOM_PLUGIN] && !reviewed.has(fingerprint(plugin))) problems.push(`the build runs the plugin ${plugin.name}, which isn't one the third-party notices' record has reviewed (Vite's, React's, Tailwind's or backroom's): it could bring in files without reporting them`)
      }
      // Plugins handed to the bundler directly are never Vite's own.
      const environments = [config, ...Object.values(config.environments ?? {})]
      for (const plugin of new Set(environments.flatMap((environment) => rolldownPlugins(environment.build?.rolldownOptions)))) {
        problems.push(`the build hands the bundler the plugin ${plugin.name ?? '(unnamed)'} in rolldownOptions, which the third-party notices' record can't review`)
      }
      // Text an output option adds to the chunks comes from no module.
      for (const output of new Set(environments.flatMap((environment) => [environment.build?.rolldownOptions?.output, environment.build?.rollupOptions?.output].flat()).filter(Boolean))) {
        for (const option of OUTPUT_TEXT) if (output[option] !== undefined) problems.push(`the build's output option \`${option}\` adds text to the chunks that no module brings in`)
      }
      for (const plugin of config.plugins) {
        for (const hook of HOOKS) {
          const value = plugin[hook]
          const handler = typeof value === 'function' ? value : value?.handler
          if (typeof handler !== 'function') continue
          const wrapped = function (...args) {
            // The plugin's own context, except that each file it reports is recorded too.
            const context = new Proxy(this, {
              get(target, key) {
                if (key === 'addWatchFile') return (file) => { record(file); return target.addWatchFile(file) }
                const member = Reflect.get(target, key)
                return typeof member === 'function' ? member.bind(target) : member
              },
            })
            return handler.apply(context, args)
          }
          if (typeof value === 'function') plugin[hook] = wrapped
          else value.handler = wrapped
        }
      }
      if (problems.length) throw new Error(`third-party notices: ${problems.join('; ')}`)
    },
    // A stylesheet keeps an `@import` only when no pipeline resolved it; one imported `?inline`
    // ends up as a string in a script, where the public stylesheets' check doesn't look. A worker
    // is bundled by a build of its own, which this record doesn't see, inlined or not.
    transform(code, id) {
      if (STYLESHEET.test(id) && !id.startsWith('\0') && /@import\b/.test(code)) problems.push(`${id.split('?')[0]} still has an \`@import\` after the build's CSS pipeline: nothing resolved it`)
      if (WORKER.test(id)) problems.push(`${id} is a worker: its own bundle's modules are in no record`)
      return null
    },
    buildStart() {
      if (clear) rmSync(stage, { recursive: true, force: true })
      rmSync(join(stage, `${label}.json`), { force: true })
      if (!installed) {
        previousLoader = globalThis.__tw_load
        globalThis.__tw_load = loader
        installed = true
      }
    },
    buildEnd: restore,
    closeBundle: restore,
    generateBundle(_, bundle) {
      const ids = new Set()
      for (const file of Object.values(bundle)) {
        if (file.type === 'chunk') {
          for (const id of file.moduleIds) {
            ids.add(id)
            if (WORKER.test(id)) problems.push(`${id} is a worker: its own bundle's modules are in no record`)
          }
        } else if (/\.[cm]?js$/.test(file.fileName)) problems.push(`${file.fileName} is a script the build emitted outside its chunks (a worker's own bundle?): no record lists its modules`)
      }
      // A reported path that isn't absolute is relative to the build's root (Tailwind's scan globs).
      for (const file of reported) ids.add(isAbsolute(file) ? file : resolve(root, file))
      if (problems.length) this.error(`third-party notices: ${[...new Set(problems)].join('; ')}`)
      mkdirSync(stage, { recursive: true })
      writeFileSync(join(stage, `${label}.json`), `${JSON.stringify({ modules: [...ids].sort(), plugins, build: made }, null, 2)}\n`)
    },
  })
}

/** A package's notice: `{ name, version, license, text }`, or a problem when it can't be read. */
function packageNotice(dir, problems) {
  const at = join(dir, 'package.json')
  if (!existsSync(at)) {
    problems.push(`${dir} has no package.json`)
    return null
  }
  const pkg = JSON.parse(readFileSync(at, 'utf8'))
  const license = typeof pkg.license === 'string' ? pkg.license : null
  if (!pkg.name || !pkg.version || !license) {
    problems.push(`${at} names no name, version or license`)
    return null
  }
  const names = readdirSync(dir)
  const files = names.filter((name) => /^(licen[cs]e|copying)(\.(md|txt))?$/i.test(name)).sort()
  if (!files.length) {
    problems.push(`${pkg.name} ${pkg.version} (${dir}) has no license file`)
    return null
  }
  let text = files.map((name) => readFileSync(join(dir, name), 'utf8').trim()).join('\n\n')
  const end = OWN_LICENSE_ENDS[pkg.name]
  if (end) {
    if (!text.includes(end)) problems.push(`${pkg.name}'s license no longer has "${end}"`)
    else text = text.slice(0, text.indexOf(end)).trim()
  }
  // What travels with the license: an Apache-2.0 package's NOTICE, and the licenses of the code
  // a package says parts of it derive from (Rolldown's runtime helpers).
  for (const extra of names.filter((name) => /^(notice|third-party-licen[cs]e)(\.(md|txt))?$/i.test(name)).sort()) {
    text += `\n\n${readFileSync(join(dir, extra), 'utf8').trim()}`
  }
  return { name: pkg.name, version: pkg.version, license, text }
}

/** The SHA-256 of each file that configures the build (`pin`, as `buildPin` takes it), by name. */
function configurationHashes({ dir = ui, files = BUILD_FILES } = {}) {
  return Object.fromEntries(files.map((name) => [name, existsSync(join(dir, name)) ? sha256(readFileSync(join(dir, name))) : null]))
}

/**
 * Whether the staged records may be assembled into a distribution: a list of problems. Each must
 * come from a production build (not the draft's, which runs under any configuration) made under
 * exactly the configuration the inventory pins, whatever the files say now: a draft interrupted
 * after its builds, with the pinned files put back, leaves records of an unreviewed build.
 */
export function stagedUnder({ records, inventory }) {
  const problems = []
  const pinned = inventory.build?.files ?? {}
  const same = (files) => files && Object.keys(files).length === Object.keys(pinned).length && Object.entries(pinned).every(([name, hash]) => files[name] === hash)
  for (const [label, record] of Object.entries(records)) {
    if (!record.build) problems.push(`the ${label} build's record doesn't say what it was built under: run \`npm run build\``)
    else if (record.build.mode !== 'production') problems.push(`the ${label} build's record was made by \`notices.mjs --draft\`, which never ships: run \`npm run build\``)
    else if (!same(record.build.files)) problems.push(`the ${label} build's record was made under another configuration than the inventory pins: run \`npm run build\``)
  }
  return problems
}

/** Reads the inventory at `path`. */
export function readInventory(path = NOTICE_PATHS.inventory) {
  return JSON.parse(readFileSync(path, 'utf8'))
}

/**
 * The notices for a build: `{ components, problems }`. `records` are the builds' recorded files by
 * label, `stylesheets` the public stylesheets' text (their legal banners must name a component
 * found), `assets` the public files that aren't code (`{ name, bytes }`), and `inventory` the
 * reviewed list. `components` are sorted by name, each with its `sha256`. `entries` names each
 * record's entry module below the first of `own`, the directories of backroom's own sources.
 */
export function notices({ records, stylesheets = [], assets = [], inventory, inventoryDir = ui, modules = NOTICE_PATHS.modules, own: ownDirs = NOTICE_PATHS.own, entries = RECORDS }) {
  const problems = []
  const own = [ownDirs].flat().map(slashed)
  const dirs = new Set()
  const vendoredFound = new Set()
  const vendored = (inventory.vendored ?? []).map((dir) => slashed(resolve(inventoryDir, dir)))
  const listedAssets = inventory.assets ?? {}
  const sources = new Map(Object.entries(listedAssets).filter(([, entry]) => entry.source).map(([name, entry]) => [slashed(resolve(inventoryDir, entry.source)), { name, ...entry }]))
  // The inventory itself names each component and each asset source once.
  const seen = new Set()
  for (const component of inventory.components) {
    if (seen.has(component.name)) problems.push(`the inventory lists ${component.name} more than once`)
    seen.add(component.name)
  }
  for (const [label, entry] of Object.entries(entries)) {
    const record = records[label]
    if (!record) problems.push(`the ${label} build recorded no modules (third-party-stage/${label}.json)`)
    else if (!Array.isArray(record.modules) || !record.modules.map(slashed).includes(`${own[0]}/${entry}`)) problems.push(`the ${label} build's record doesn't list its entry ${entry}: it isn't a record of that build`)
  }
  for (const [label, record] of Object.entries(records)) {
    for (const raw of record.modules ?? []) {
      if (raw.startsWith('\0')) {
        const id = raw.split('?')[0]
        if (VIRTUAL[id]) dirs.add(slashed(join(modules, VIRTUAL[id])))
        else problems.push(`${label}: the bundler's module ${JSON.stringify(id)} has no known owner`)
        continue
      }
      const id = slashed(raw.split('?')[0])
      if (!isAbsolute(id) && !/^[A-Za-z]:\//.test(id)) {
        problems.push(`${label}: ${id} isn't a file the build can place`)
        continue
      }
      // A file of a vendored directory is a reviewed one, byte for byte: its asset's component.
      if (vendored.some((dir) => within(id, dir))) {
        const entry = sources.get(id)
        if (!entry) problems.push(`${label}: ${id} is in a vendored directory but isn't a reviewed asset source`)
        else if (!existsSync(id) || sha256(readFileSync(id)) !== entry.sha256) problems.push(`${label}: ${id} isn't the reviewed file`)
        else vendoredFound.add(entry.component)
        continue
      }
      const dir = packageDirOf(id)
      if (dir) dirs.add(dir)
      // A scan pattern (Tailwind's) reads only files the build also reports one by one, but it
      // must stay within backroom's own sources too.
      else {
        const place = /[*?{[]/.test(id) ? id.slice(0, id.search(/[*?{[]/)).replace(/[\\/][^\\/]*$/, '') : id
        if (!own.some((dir) => within(place, dir))) problems.push(`${label}: ${id} is outside backroom's sources (${own.map((dir) => relative(inventoryDir, dir) || '.').join(', ')}) and every package`)
      }
    }
  }
  const found = [...dirs].sort().map((dir) => packageNotice(dir, problems)).filter(Boolean)
  for (const text of stylesheets) {
    // An import left for the browser is one no pipeline resolved: nothing places what it loads.
    for (const [rule] of text.matchAll(/@import\b[^;]*/g)) problems.push(`a stylesheet still has \`${rule.trim()}\`, which no build resolved`)
    for (const banner of bannersOf(text)) {
      if (!found.some((component) => component.name === banner.name && component.version === banner.version)) problems.push(`the stylesheet carries ${banner.name} ${banner.version}, which no recorded module brings in`)
    }
  }
  // A public asset is a reviewed file of a reviewed component, byte for byte, as is a vendored
  // file a build read.
  const fromInventory = (name, where) => {
    const component = inventory.components.find((candidate) => candidate.name === name)
    if (!component?.text) { problems.push(`${where}: the inventory has no component ${name} with its license text`); return }
    if (!found.some((other) => other.name === component.name)) {
      found.push({ name: component.name, version: component.version, license: component.license, text: readFileSync(join(inventoryDir, component.text), 'utf8').trim() })
    }
  }
  for (const { name, bytes } of assets) {
    const entry = listedAssets[name]
    if (!entry) { problems.push(`${name} isn't a reviewed asset: add it to the inventory's assets with its component`); continue }
    if (entry.sha256 !== sha256(bytes)) { problems.push(`${name} isn't the reviewed file (sha256 ${sha256(bytes)})`); continue }
    fromInventory(entry.component, name)
  }
  for (const name of [...vendoredFound].sort()) fromInventory(name, 'a vendored file')
  for (const name of Object.keys(listedAssets)) if (!assets.some((asset) => asset.name === name)) problems.push(`the inventory's asset ${name} isn't in the build`)
  const components = found.map((component) => ({ ...component, sha256: sha256(component.text) })).sort((a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1))
  // The found components are the inventory's, exactly.
  const label = (component) => `${component.name} ${component.version} (${component.license})`
  for (const component of components) {
    const listed = inventory.components.find((candidate) => candidate.name === component.name)
    if (!listed) problems.push(`${label(component)} is bundled but not in the inventory (license text sha256 ${component.sha256})`)
    else if (label(listed) !== label(component)) problems.push(`${label(component)} is bundled; the inventory has ${label(listed)}`)
    else if (listed.sha256 !== component.sha256) problems.push(`${label(component)}'s license text has sha256 ${component.sha256}; the inventory reviewed ${listed.sha256}`)
  }
  for (const listed of inventory.components) if (!components.some((component) => component.name === listed.name)) problems.push(`${label(listed)} is in the inventory but nothing bundled brings it in`)
  return { components, problems }
}

/** Reads the builds' records from `stage`, by label. */
export function readRecords(stage = NOTICE_PATHS.stage) {
  if (!existsSync(stage)) return {}
  return Object.fromEntries(readdirSync(stage).filter((name) => name.endsWith('.json')).map((name) => [name.slice(0, -'.json'.length), JSON.parse(readFileSync(join(stage, name), 'utf8'))]))
}

/** The public files of the app's build directory `appStage`: its stylesheets and its assets. */
export function publicFiles(appStage) {
  const names = existsSync(appStage) ? readdirSync(appStage, { recursive: true }).filter((name) => statSync(join(appStage, name)).isFile()).map((name) => name.split(sep).join('/')) : []
  return {
    stylesheets: names.filter((name) => name.endsWith('.css')).map((name) => readFileSync(join(appStage, name), 'utf8')),
    // A source map isn't an asset: the check refuses it as a public file.
    assets: names.filter((name) => !/\.(js|css|map)$/.test(name)).map((name) => ({ name, bytes: readFileSync(join(appStage, name)) })),
  }
}

/**
 * The inventory today's records and `appStage` would need, for review: `{ draft, problems }`.
 * Today's assets keep their reviewed component and source; their bytes are hashed as they are
 * now, as are the files that configure the build (`pin`, as `buildPin` takes it). `problems` are
 * what no inventory can fix: a missing or foreign record, a file nothing places, a package without
 * a license, a package installed at another version than the lockfile's, a configuration file a
 * tool would discover.
 */
export function draftInventory({ stage = NOTICE_PATHS.stage, appStage, inventory = readInventory(), inventoryDir = ui, modules, own, entries, pin = {} } = {}) {
  const { stylesheets, assets } = publicFiles(appStage)
  const candidate = {
    vendored: inventory.vendored ?? [],
    components: inventory.components.filter((component) => component.text),
    assets: Object.fromEntries(assets.map(({ name, bytes }) => [name, { ...(inventory.assets?.[name] ?? { component: '?' }), sha256: sha256(bytes) }])),
  }
  const { components, problems } = notices({ records: readRecords(stage), stylesheets, assets, inventory: candidate, inventoryDir, modules, own, entries })
  const draft = {
    vendored: candidate.vendored,
    components: components.map(({ name, version, license, sha256: hash }) => {
      const text = candidate.components.find((component) => component.name === name)?.text
      return { name, version, license, sha256: hash, ...(text ? { text } : {}) }
    }),
    assets: candidate.assets,
    build: {
      files: Object.fromEntries((pin.files ?? BUILD_FILES).map((name) => [name, sha256(readFileSync(join(pin.dir ?? ui, name)))])),
      absent: DISCOVERED,
    },
  }
  // What only differs from the inventory is the draft's to show, not a problem.
  return { draft, problems: [...problems.filter((problem) => !/inventory|isn't the reviewed file/.test(problem)), ...buildPin({ ...pin, inventory: draft, hashes: false })] }
}

/** Runs the app's and the kit's production builds into their staging directories. */
function buildStages() {
  for (const [command, args] of [['npx', ['vite', 'build', '--logLevel', 'warn']], [process.execPath, ['scripts/kit.mjs']]]) {
    // The draft pins the configuration anew, so the builds don't hold it to the old pins.
    const run = spawnSync(command, args, { cwd: ui, stdio: ['ignore', 'ignore', 'inherit'], shell: process.platform === 'win32', env: { ...process.env, BACKROOM_NOTICES_DRAFT: '1' } })
    if (run.status !== 0) throw new Error(`${[command, ...args].join(' ')} failed (exit ${run.status})`)
  }
}

/**
 * `--draft`: runs `build` (the production builds into their staging directories), drafts the
 * inventory from what they staged, and removes the staging again. Returns `{ status, draft,
 * problems, plugins }`: status 1 when a build fails or its records are incomplete, which no
 * inventory could fix; `plugins` are the plugins each build ran, by label.
 */
export function runDraft({ build = buildStages, appStage = join(ui, 'dist-stage'), staged = [appStage, join(ui, 'kit-stage'), NOTICE_PATHS.stage], ...options } = {}) {
  try {
    build()
    const plugins = Object.fromEntries(Object.entries(readRecords(options.stage)).map(([label, record]) => [label, record.plugins ?? []]))
    const { draft, problems } = draftInventory({ appStage, ...options })
    return { status: problems.length ? 1 : 0, draft, problems, plugins }
  } catch (error) {
    return { status: 1, draft: null, problems: [error.message], plugins: {} }
  } finally {
    for (const dir of staged) rmSync(dir, { recursive: true, force: true })
  }
}

// `node scripts/notices.mjs --draft`: runs the app's and the kit's production builds, prints the
// inventory they would need, to compare with `third-party.json` when a dependency or a file that
// configures the build changes, and removes their staging again. The plugins each build ran go
// to stderr: each must be Vite's, React's, Tailwind's or backroom's own. Review each new or changed
// license text and each plugin before copying the draft over. It exits 1 when a build fails or
// its records are incomplete.
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1] && process.argv.includes('--draft')) {
  const { status, draft, problems, plugins } = runDraft()
  for (const [label, names] of Object.entries(plugins)) console.error(`notices: the ${label} build ran ${names.join(', ')}`)
  if (draft) console.log(JSON.stringify(draft, null, 2))
  for (const problem of problems) console.error(`notices: ${problem}`)
  process.exit(status)
}
