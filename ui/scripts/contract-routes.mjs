// The wire contract's route table (`x-routes` in src/api/contract.schema.json): which entry a
// request hits, and what a status's reply must be. The same rules as the Rust harness's matcher
// (crates/backroom-contract/src/routes.rs); both run crates/backroom-contract/route_vectors.json.

const UNCHECKED = 'unchecked'

/** One rank per segment (literal 0, parameter 1, catch-all 2), or null when `pattern` doesn't match. */
function rank(pattern, segments) {
  const parts = pattern.replace(/^\//, '').split('/')
  const ranks = []
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i]
    if (part.startsWith('{*')) {
      const rest = segments.slice(i)
      if (rest.length === 0 || rest.join('/') === '') return null
      ranks.push(2)
      return ranks
    }
    if (i >= segments.length) return null
    const segment = segments[i]
    if (part.startsWith('{')) {
      if (segment === '') return null
      ranks.push(1)
    } else if (part === segment) {
      ranks.push(0)
    } else {
      return null
    }
  }
  return parts.length === segments.length ? ranks : null
}

function less(a, b) {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i] < b[i]
  return a.length < b.length
}

/** Whether an entry (`mount: "both" | "session"`) is on `mount` (`session` | `bearer`). */
const allows = (entry, mount) => entry.mount === 'both' || mount === 'session'

/**
 * The entry for `method` on `path` (the request path without its mount prefix; any query is
 * ignored): `{ skip: true }` for `HEAD`, `{ entry }`, `{ methodNotAllowed: true }` when a route
 * has the path but not the method, or `{}` when no entry has the path. Path first, over every
 * method, then the method, as the router does.
 */
export function find(bundle, method, path, mount = 'session') {
  method = method.toUpperCase()
  if (method === 'HEAD') return { skip: true }
  let bare = path.split(/[?#]/)[0]
  if (bare.startsWith('/')) bare = bare.slice(1)
  const segments = bare.split('/')
  let best = null
  for (const entry of bundle['x-routes']) {
    if (!allows(entry, mount)) continue
    const r = rank(entry.path, segments)
    if (r && (!best || less(r, best.rank))) best = { rank: r, path: entry.path }
  }
  if (!best) return {}
  const atPath = bundle['x-routes'].filter((entry) => allows(entry, mount) && entry.path === best.path)
  const entry = atPath.find((e) => e.method === method) ?? atPath.find((e) => e.method === 'ANY')
  return entry ? { entry } : { methodNotAllowed: true }
}

/**
 * What `entry` may answer with `status` on `mount`: `{ defs: [...] }`, `{ empty: true }`,
 * `{ any: true }`, `{ unchecked: true }`, or null when the status isn't in the contract.
 */
export function expect(bundle, entry, status, mount = 'session') {
  const exact = String(status)
  const klass = `${Math.floor(status / 100)}xx`
  const session = mount === 'session' ? entry.session ?? {} : {}
  const replies = entry.replies ?? {}
  const pick = [session[exact], replies[exact], session[klass], replies[klass], bundle['x-errors'][klass]]
  const keys = [exact in session, exact in replies, klass in session, klass in replies, klass in bundle['x-errors']]
  const at = keys.indexOf(true)
  if (at < 0) return null
  const value = pick[at]
  if (value === null) return { empty: true }
  if (value === '*') return { any: true }
  if (value === UNCHECKED) return { unchecked: true }
  return { defs: Array.isArray(value) ? value : [value] }
}

export const label = (entry) => `${entry.method} ${entry.path}`
