import { createHash } from 'node:crypto'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'
import { backroomPlugin, recordModules } from './scripts/notices.mjs'
import { assetPrefix } from './scripts/prefix.mjs'

/** Where the SPA's files are served: Vite writes it into the stylesheet's URLs. */
const base = `${assetPrefix}/app/`

/**
 * Gives each font `app.css` loads the `?id=<hash>` the Rust side checks before it serves a file as
 * `immutable` (the first 8 bytes of its SHA-256, in hex), the way the shell links `app.css` and
 * `app.js`. Without it a font would be revalidated on every page load.
 */
function stampFonts(): Plugin {
  return {
    name: 'backroom-stamp-fonts',
    enforce: 'post',
    generateBundle(_, bundle) {
      const fonts = Object.values(bundle).filter((file) => file.type === 'asset' && file.fileName.endsWith('.woff2'))
      for (const sheet of Object.values(bundle)) {
        if (sheet.type !== 'asset' || !sheet.fileName.endsWith('.css')) continue
        let css = String(sheet.source)
        for (const font of fonts) {
          if (font.type !== 'asset') continue
          const id = createHash('sha256').update(font.source).digest('hex').slice(0, 16)
          css = css.replaceAll(`${base}${font.fileName})`, `${base}${font.fileName}?id=${id})`)
        }
        sheet.source = css
      }
    },
  }
}

/**
 * The test build is one file that the jsdom tests run as a function body, where `import.meta`
 * doesn't parse. Vite's chunk loader names it, but with every part inlined the loader is never
 * given a chunk to fetch, so that code never runs: an empty object stands in for it.
 */
function testBundleWithoutImportMeta(): Plugin {
  return {
    name: 'backroom-test-bundle-without-import-meta',
    enforce: 'post',
    renderChunk(code) {
      return code.includes('import.meta') ? { code: code.replaceAll('import.meta', '({})'), map: null } : null
    },
  }
}

// Deterministic file names: the Rust side links them with `?id=<hash>` and serves them with
// `immutable` caching and Brotli/Gzip content negotiation. The parts loaded on demand (the charts
// and the screens in `src/pages/lazy.tsx`) are chunks named by a hash of their content, flat beside
// `app.js` (`charts-<hash>.js`), which `app.js` imports by that name: a changed chunk always has a
// new name, so the server caches every chunk for good whatever its query. No `modulepreload` links
// are inserted (a strict CSP would need a nonce on each); a chunk's own imports are already in
// `app.js`.
//
// `vite build --mode test` (what `npm test` runs) builds the jsdom tests' bundle into `test-dist/`
// with `__BACKROOM_TEST__` true, which turns on the cache's read-only test hook. The production
// build (`npm run build`) has it false, so the hook is dropped, and writes `dist-stage/`, which
// `scripts/dist.mjs` assembles into the distribution and syncs into the crate. The production build
// also records the modules it bundled (`scripts/notices.mjs`), from which `dist.mjs` writes
// `THIRD-PARTY-NOTICES.txt` and holds it to the reviewed `third-party.json`; the record runs only
// reviewed plugins, so backroom's own are marked with `backroomPlugin`, and only from the reviewed
// configuration: `third-party.json` pins this file's SHA-256 with the others that configure the
// builds (its `build.files`), so after editing it run `node scripts/notices.mjs --draft` and
// commit the inventory it prints. Nothing is discovered: PostCSS's options are inline here (an
// empty list, as Tailwind's own plugin does the CSS work) and no `.env` file is read. The test
// build stays one file: jsdom loads each window's bundle anew, and one file keeps that within its
// memory budget.
export default defineConfig(({ mode }) => {
  const test = mode === 'test'
  return {
    plugins: [react(), tailwindcss(), backroomPlugin(stampFonts()), ...(test ? [testBundleWithoutImportMeta()] : [recordModules('app', { clear: true })])],
    base,
    publicDir: false,
    envDir: false,
    css: { postcss: { plugins: [] } },
    define: { __BACKROOM_TEST__: JSON.stringify(test) },
    build: {
      outDir: test ? 'test-dist' : 'dist-stage',
      emptyOutDir: true,
      cssCodeSplit: false,
      // The fonts stay files of their own next to `app.css` (fetched once, cached for good), never
      // base64 inside the stylesheet or the bundle.
      assetsInlineLimit: (file: string) => (file.endsWith('.woff2') ? false : undefined),
      modulePreload: false,
      rolldownOptions: {
        input: 'src/main.tsx',
        // Keep `core` apart from the entry: merged back, the chunks would import `./app.js` again.
        experimental: { chunkOptimization: { mergeCommonChunks: false } },
        output: {
          entryFileNames: 'app.js',
          chunkFileNames: '[name]-[hash].js',
          assetFileNames: (asset) => (asset.names?.some((name) => name.endsWith('.css')) ? 'app.css' : '[name][extname]'),
          // Every module the entry loads up front goes into one content-hashed `core` chunk, so
          // `app.js` is a facade nothing else imports. Otherwise a chunk would import shared code
          // from `./app.js` itself: a URL without the shell's `?id=`, so a second copy of the app.
          codeSplitting: test ? false : { groups: [{ name: 'core', tags: ['$initial'] }, { name: 'core', test: /rolldown[\\/]runtime/ }] },
        },
      },
    },
  }
})
