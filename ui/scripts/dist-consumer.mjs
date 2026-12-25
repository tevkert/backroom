// A clean consumer of backroom's browser distribution: another backend serving a copy of it the way
// `crates/backroom/docs/embedding.md` says, checked from the outside.
//
//   node scripts/dist-consumer.mjs dist        # from ui/, after npm run build
//
// It copies the distribution into a new temporary directory (no path into this checkout survives
// the copy), runs the copy's own checker on it, serves it with `dist-server.mjs` and the example
// shell with a hostile bootstrap, runs the copy's checker against the server, and fetches every
// file the shell and the stylesheet name, as each representation, and the third-party notices.
// Then it cuts a required notice out of fresh copies, or a license text short, re-recording the
// manifest so the copy agrees with itself, and requires the shipped checker to refuse each one.
import { createHash, randomBytes } from 'node:crypto'
import { spawn, spawnSync } from 'node:child_process'
import { cpSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { request } from 'node:http'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { brotliDecompressSync, gunzipSync } from 'node:zlib'
import { JSDOM } from 'jsdom'
import { serveDistribution } from './dist-server.mjs'
import { rewriteNotice } from './tamper.mjs'

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')

/**
 * The bootstrap as `embedding.md` says to write it: JSON with every `<`, `>` and `&` as `\u003c`,
 * `\u003e` and `\u0026`, so no value can close the element.
 */
export function bootstrapJson(value) {
  return JSON.stringify(value).replace(/[<>&]/g, (char) => `\\u${char.charCodeAt(0).toString(16).padStart(4, '0')}`)
}

/**
 * The example shell with its placeholders filled from the manifest, a nonce and `bootstrap`, and a
 * `modulepreload` per `entries.preload` chunk after the font preloads (the example can't name a
 * build's chunks, so the guide says to add them).
 */
export function renderShell(example, manifest, nonce, bootstrap) {
  const ids = new Map(manifest.files.filter((file) => file.role === 'public').map((file) => [file.path.split('/').pop(), file.id]))
  const modules = (manifest.entries.preload ?? []).map((path) => `<link rel="modulepreload" href="${manifest.assetPrefix}/${path.slice('public/'.length)}" nonce="${nonce}">`).join('')
  const filled = example.replace(/\{\{([^}]+)\}\}/g, (match, name) => (name === 'nonce' ? nonce : ids.get(name) ?? match)).replace('<meta name="robots"', `${modules}<meta name="robots"`)
  return filled.replace(/(<script type="application\/json" id="backroom-bootstrap">)[^]*?(<\/script>)/, (_, open, close) => `${open}${bootstrapJson(bootstrap)}${close}`)
}

/** Runs `node <args>` without blocking this process (whose server it may be talking to). */
function run(args) {
  return new Promise((done) => {
    const child = spawn(process.execPath, args, { stdio: ['ignore', 'pipe', 'pipe'] })
    let output = ''
    child.stdout.on('data', (chunk) => { output += chunk })
    child.stderr.on('data', (chunk) => { output += chunk })
    child.on('close', (status) => done({ status, output }))
  })
}

/** One request: `{ status, headers, body }` with the body as sent (never decoded). */
function get(url, headers = {}) {
  return new Promise((done, fail) => {
    const req = request(url, { headers }, (response) => {
      const chunks = []
      response.on('data', (chunk) => chunks.push(chunk))
      response.on('end', () => done({ status: response.statusCode, headers: response.headers, body: Buffer.concat(chunks) }))
    })
    req.on('error', fail)
    req.end()
  })
}

export async function consume(source) {
  const problems = []
  const fail = (what) => problems.push(what)
  const copy = mkdtempSync(join(tmpdir(), 'backroom-consumer-'))
  let server
  try {
    cpSync(source, copy, { recursive: true })
    const manifest = JSON.parse(readFileSync(join(copy, 'distribution.json'), 'utf8'))
    const checker = join(copy, manifest.entries.checker)
    const dir = spawnSync(process.execPath, [checker, '--dir', copy], { encoding: 'utf8' })
    if (dir.status !== 0) fail(`the shipped checker refuses the copy:\n${dir.stdout}${dir.stderr}`)

    // The example shell with a bootstrap that tries to break out of its element.
    const example = readFileSync(join(copy, manifest.entries.snippets.shellExample), 'utf8')
    const startBootstrap = example.match(/<script type="application\/json" id="backroom-bootstrap">([^]*?)<\/script>/)
    const bootstrap = { ...JSON.parse(startBootstrap[1]), brand: '</script><script>window.pwned=1</script>', loadingLabel: '<!--' }
    const nonce = randomBytes(12).toString('base64')
    const html = renderShell(example, manifest, nonce, bootstrap)
    server = await serveDistribution(copy, { shell: { path: '/admin', html, nonce } })
    const origin = server.origin

    const url = await run([checker, '--url', origin, '--manifest', join(copy, 'distribution.json')])
    if (url.status !== 0) fail(`the shipped checker refuses the server:\n${url.output}`)

    // The served shell parses to exactly one bootstrap element, which gives the values back, and
    // to no script beyond the snippets and the app's module.
    const shell = await get(`${origin}/admin`)
    if (shell.status !== 200) fail(`the shell answered ${shell.status}`)
    const dom = new JSDOM(shell.body.toString('utf8'))
    try {
      const document = dom.window.document
      const elements = document.querySelectorAll('script#backroom-bootstrap')
      if (elements.length !== 1) fail(`${elements.length} bootstrap elements`)
      else {
        let parsed = {}
        try {
          parsed = JSON.parse(elements[0].textContent)
        } catch (error) {
          fail(`the bootstrap isn't JSON (${error.message}): a value closed its element`)
        }
        if (parsed.brand !== bootstrap.brand || parsed.loadingLabel !== bootstrap.loadingLabel) fail(`the bootstrap came back as ${JSON.stringify([parsed.brand, parsed.loadingLabel])}`)
      }
      const scripts = [...document.querySelectorAll('script')]
      const executable = scripts.filter((script) => script.type !== 'application/json')
      const snippets = [manifest.entries.snippets.theme, manifest.entries.snippets.schemaPrefetch].map((path) => readFileSync(join(copy, path), 'utf8'))
      const expected = executable.length === 3 && executable[0].textContent === snippets[0] && executable[1].textContent === snippets[1] && executable[2].getAttribute('src')?.startsWith(`${manifest.assetPrefix}/app/app.js?id=`)
      if (!expected || scripts.length !== 4) fail(`the shell has other scripts than the bootstrap, the two snippets and app.js: ${scripts.map((script) => script.outerHTML.slice(0, 80)).join(' | ')}`)
      if (executable.some((script) => script.getAttribute('nonce') !== nonce)) fail("a script doesn't carry the nonce")
    } finally {
      dom.window.close()
    }

    // Everything the shell and the stylesheet name, as each representation.
    const publicByUrl = new Map(manifest.files.filter((file) => file.role === 'public').map((file) => [file.url, file]))
    const named = [...shell.body.toString('utf8').matchAll(/\s(?:href|src)="([^"]*)"/g)].map((match) => match[1].replaceAll('&amp;', '&')).filter((target) => target.startsWith(`${manifest.assetPrefix}/`))
    const css = publicByUrl.get(`${manifest.assetPrefix}/${manifest.entries.stylesheet.slice('public/'.length)}`)
    const cssText = readFileSync(join(copy, css.path), 'utf8')
    named.push(...[...cssText.matchAll(/url\(\s*["']?([^)"']+)["']?\s*\)/g)].map((match) => match[1]).filter((target) => target.startsWith(`${manifest.assetPrefix}/`)))
    const files = new Set()
    for (const target of named) {
      const [path, query = ''] = target.split('?')
      const file = publicByUrl.get(path)
      if (!file) { fail(`${target} names no public file`); continue }
      // A content-hashed chunk is named by its plain URL: its name already changes with its bytes.
      if (file.cache !== 'immutable' && new URLSearchParams(query).get('id') !== file.id) fail(`${target}: not the file's id ${file.id}`)
      files.add(file)
    }
    files.add(publicByUrl.get(`${manifest.assetPrefix}/${manifest.entries.kit.slice('public/'.length)}`))
    // And every chunk `app.js` imports, up front or on demand, by its plain URL as the browser asks.
    const chunks = manifest.files.filter((file) => file.role === 'public' && file.cache === 'immutable')
    for (const chunk of chunks) files.add(chunk)
    if (!(manifest.entries.preload ?? []).every((path) => chunks.some((chunk) => chunk.path === path))) fail(`entries.preload names a file that isn't an immutable chunk: ${manifest.entries.preload}`)
    for (const file of files) {
      const representations = [{ coding: 'identity', id: file.id }, ...file.encodings]
      for (const representation of representations) {
        const reply = await get(`${origin}${file.url}`, { 'accept-encoding': representation.coding })
        const decoded = representation.coding === 'br' ? brotliDecompressSync(reply.body) : representation.coding === 'gzip' ? gunzipSync(reply.body) : reply.body
        if (reply.status !== 200 || sha256(decoded) !== file.sha256) fail(`${file.url} (${representation.coding}): ${reply.status}, decodes to ${sha256(decoded)}`)
        if (reply.headers.etag !== `"${representation.id}"`) fail(`${file.url} (${representation.coding}): ETag ${reply.headers.etag}`)
        const fresh = await get(`${origin}${file.url}`, { 'accept-encoding': representation.coding, 'if-none-match': reply.headers.etag ?? '' })
        if (fresh.status !== 304) fail(`${file.url} (${representation.coding}): revalidating answered ${fresh.status}`)
      }
      const versioned = await get(`${origin}${file.url}?id=${file.id}`)
      const expected = file.cache === 'revalidate' ? 'public, no-cache' : 'public, max-age=31536000, immutable'
      if (versioned.headers['cache-control'] !== expected) fail(`${file.url}?id=: Cache-Control ${versioned.headers['cache-control']}`)
      if (file.cache === 'immutable') {
        const plain = await get(`${origin}${file.url}`)
        if (plain.headers['cache-control'] !== expected) fail(`${file.url}: a chunk's Cache-Control is ${plain.headers['cache-control']}`)
      }
    }

    // The third-party notices, served as text beside the app.
    const notices = manifest.files.find((file) => file.path === manifest.entries.notices.path)
    const served = await get(`${origin}${notices.url}`)
    if (served.status !== 200 || served.headers['content-type'] !== 'text/plain; charset=utf-8' || sha256(served.body) !== notices.sha256) fail(`${notices.url}: ${served.status}, ${served.headers['content-type']}, sha256 ${sha256(served.body)}`)
    files.add(notices)

    // A copy without a required notice: React's cut with the component still listed, the fonts'
    // cut with the component unlisted too (the fonts themselves still need it), and React's
    // license text cut short (the manifest recorded the text's hash).
    for (const [what, name, change, code] of [
      ["React's notice cut", 'react', {}, 'notice.missing'],
      ["Inter's notice cut and unlisted", 'Inter', { unlist: true }, 'notice.missing'],
      ["React's license text cut to its first words", 'react', { text: 'MIT License' }, 'notice.changed'],
    ]) {
      const cut = mkdtempSync(join(tmpdir(), 'backroom-consumer-cut-'))
      try {
        cpSync(source, cut, { recursive: true })
        rewriteNotice({ file: join(cut, manifest.entries.notices.path), manifestPath: join(cut, 'distribution.json'), name, ...change })
        const result = spawnSync(process.execPath, [join(cut, manifest.entries.checker), '--dir', cut], { encoding: 'utf8' })
        const lines = result.stdout.split('\n').filter(Boolean)
        if (result.status !== 1 || !lines.length || !lines.every((line) => line.startsWith(`${code} `))) fail(`the shipped checker doesn't refuse a copy with ${what} for that alone (exit ${result.status}):\n${result.stdout}${result.stderr}`)
      } finally {
        rmSync(cut, { recursive: true, force: true })
      }
    }
    return { problems, files: files.size }
  } finally {
    await server?.close()
    rmSync(copy, { recursive: true, force: true })
  }
}

if (fileURLToPath(import.meta.url) === process.argv[1]) {
  const source = process.argv[2]
  if (!source) {
    console.error('usage: dist-consumer.mjs <distribution directory>')
    process.exit(2)
  }
  const started = performance.now()
  const { problems, files } = await consume(resolve(source))
  if (problems.length) {
    console.error(`dist-consumer: ${problems.length} problem${problems.length === 1 ? '' : 's'}:\n  ${problems.join('\n  ')}`)
    process.exit(1)
  }
  console.log(`dist-consumer: ok (a copy served and checked, ${files} files fetched as each representation, ${((performance.now() - started) / 1000).toFixed(1)} s)`)
}
