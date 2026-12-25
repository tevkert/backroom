// A second server for backroom's browser distribution, written from `crates/backroom/docs/embedding.md`
// alone: `public/` under the prefix with `?id=` caching, chunks cached for good, the kit's rule, Accept-Encoding negotiation
// from the precompressed siblings, strong ETags and `304`, and `404` for everything else under the
// prefix. `dist-consumer.mjs` serves a copied distribution with it, and `dist.mjs --self-test`
// breaks it on purpose to prove `dist-check --url` notices.
import { readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { join } from 'node:path'

const IMMUTABLE = 'public, max-age=31536000, immutable'
const PREFERENCE = ['br', 'gzip', 'identity']

/**
 * The representation to send for `header` (RFC 9110 `Accept-Encoding`), preferring `br`, then
 * `gzip`, then identity on equal weights; `null` when none is acceptable.
 */
export function negotiate(header, available) {
  if (header === undefined) return 'identity'
  const weights = new Map()
  for (const part of header.split(',')) {
    const [name, ...params] = part.trim().toLowerCase().split(';')
    if (!name) continue
    const q = params.map((param) => param.trim()).find((param) => param.startsWith('q='))
    const coding = name === 'x-gzip' ? 'gzip' : name
    weights.set(coding, Math.max(weights.get(coding) ?? 0, q === undefined ? 1 : Number(q.slice(2))))
  }
  // Identity stays acceptable unless excluded, but below any coding the client listed, as
  // backroom ranks it.
  const weight = (coding) => weights.get(coding) ?? weights.get('*') ?? (coding === 'identity' ? 0.001 : 0)
  let best = null
  for (const coding of PREFERENCE) {
    if (coding !== 'identity' && !available.includes(coding)) continue
    const w = weight(coding)
    if (!(w > 0)) continue
    if (best === null || w > best.w) best = { coding, w }
  }
  return best?.coding ?? null
}

/** Whether an `If-None-Match` header names `etag` (or is `*`). */
const matches = (header, etag) => header !== undefined && header.split(',').some((tag) => tag.trim() === etag || tag.trim() === '*')

/**
 * Serves the distribution at `dir` on an ephemeral port: `{ origin, manifest, close }`. `shell` is
 * `{ path, html }`, served as the panel's page with the shell's headers. `faults` breaks one thing
 * on purpose: `etag` (a URL whose identity ETag is wrong), `encoding` (a URL whose `br` answer says
 * `gzip`), `expose` (a URL under the prefix answered `200`), `vary` (a URL whose identity
 * answer has no `Vary`), `sniff` (a URL whose identity answer has no `nosniff`).
 */
export function serveDistribution(dir, { shell = null, faults = {} } = {}) {
  const manifest = JSON.parse(readFileSync(join(dir, 'distribution.json'), 'utf8'))
  const prefix = manifest.assetPrefix
  const files = new Map(manifest.files.filter((file) => file.role === 'public').map((file) => [file.url, file]))
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://localhost')
    const send = (status, headers, body) => {
      response.writeHead(status, headers)
      response.end(request.method === 'HEAD' ? undefined : body)
    }
    if (shell && url.pathname === shell.path) {
      return send(200, {
        'content-type': 'text/html; charset=utf-8',
        'cache-control': 'private, no-store',
        'x-frame-options': 'DENY',
        'referrer-policy': 'no-referrer',
        'content-security-policy': `frame-ancestors 'none'; script-src 'nonce-${shell.nonce}'; style-src 'self' 'nonce-${shell.nonce}'`,
      }, shell.html)
    }
    if (url.pathname === faults.expose) return send(200, { 'content-type': 'text/javascript; charset=utf-8' }, 'exposed')
    const file = files.get(url.pathname)
    if (request.method !== 'GET' && request.method !== 'HEAD') return send(405, {}, '')
    if (!file) return send(404, { 'content-type': 'text/plain; charset=utf-8' }, url.pathname.startsWith(`${prefix}/`) ? 'not found' : 'unknown')
    const coding = negotiate(request.headers['accept-encoding'], file.encodings.map((encoding) => encoding.coding))
    if (coding === null) return send(406, { vary: 'Accept-Encoding' }, '')
    const representation = coding === 'identity' ? file : file.encodings.find((encoding) => encoding.coding === coding)
    const etag = coding === 'identity' && url.pathname === faults.etag ? '"0000000000000000"' : `"${representation.id}"`
    // A chunk named by its content hash is cached for good whatever the query.
    const versioned = file.cache === 'immutable' || (file.cache === 'versioned' && url.searchParams.getAll('id').includes(file.id))
    const headers = {
      etag,
      'cache-control': versioned ? IMMUTABLE : file.cache === 'versioned' ? 'no-cache' : 'public, no-cache',
      vary: 'Accept-Encoding',
    }
    if (coding === 'identity' && url.pathname === faults.vary) delete headers.vary
    if (matches(request.headers['if-none-match'], etag)) return send(304, headers, '')
    headers['content-type'] = file.contentType
    if (coding !== 'identity') headers['content-encoding'] = coding === 'br' && url.pathname === faults.encoding ? 'gzip' : coding
    if (file.cache === 'revalidate' && !(coding === 'identity' && url.pathname === faults.sniff)) headers['x-content-type-options'] = 'nosniff'
    const body = readFileSync(join(dir, representation.path))
    headers['content-length'] = String(body.length)
    return send(200, headers, body)
  })
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address()
      resolve({ origin: `http://127.0.0.1:${port}`, manifest, close: () => new Promise((done) => server.close(done)) })
    })
  })
}
