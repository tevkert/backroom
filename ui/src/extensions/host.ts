import { counts } from './counts'
import { bootstrap, hostReply, rawRequest, SIGNED_OUT } from '../api/client'
import type { UploadReceipt } from '../api/types'
import { toastOutside } from '../components/feedback'
import { pageNonce } from '../lib/brand'
import { currentGeneration, onIdentityReset } from '../lib/data'
import { navigate as routerNavigate } from '../router'
import type { BackroomHostV1, FieldHostV1, HostError as AbiHostError, HostErrorCode, ToastOptions, ToastTone } from './abi'
import { CORE_MEMBERS, type ExtendedMember } from './abiLists'
import { modalMembers } from './modals'
import { adoptedSheets, declaration } from './registry'

export type { BackroomHostV1, FieldHostV1, HostErrorCode, ToastTone } from './abi'

/** A host call's refusal: the action or record isn't available, a modal is open, or a path is out of bounds. */
export class HostError extends Error implements AbiHostError {
  readonly code: HostErrorCode

  constructor(code: HostErrorCode) {
    super(code)
    this.name = 'HostError'
    this.code = code
  }
}

/** A file field's upload, bound to that field and counted in its form's `uploading`. */
export interface FieldUpload {
  upload(file: File): Promise<UploadReceipt>
}

/** What `createHost` builds a host for: the mount's lifetime, its tag, and its seam's scope. */
export interface HostScope {
  lifetime: AbortSignal
  tag: string
  /** The calling element's page (a page element or a page-board widget): its items refresh after an action. */
  page?: string | null
  /** A file field's upload; absent everywhere else. */
  field?: FieldUpload
}

/** Core members: no `extendHost` may register these names. */
const CORE = new Set<string>(CORE_MEMBERS)

/** Members added later, in registration order. */
const added: [ExtendedMember, (scope: HostScope) => unknown][] = []
let built = false

/**
 * Adds host member `name`, built per host by `build`. Called once at module load: a core name, a
 * name already added, or a call after the first host was built throws. A new member is declared in
 * `abi.ts` and listed in `EXTENDED_MEMBERS` first.
 */
export function extendHost<K extends ExtendedMember>(name: K, build: (scope: HostScope) => NonNullable<BackroomHostV1[K]>) {
  if (CORE.has(name)) throw new Error(`backroom: \`${name}\` is a core host member`)
  if (added.some(([known]) => known === name)) throw new Error(`backroom: host member \`${name}\` is added twice`)
  if (built) throw new Error(`backroom: host member \`${name}\` is added after the first host was built`)
  added.push([name, build])
}

// Every element request aborts on a sign-out and on an identity reset (never on a routine deny).
let session = new AbortController()
let wired = false
function endSession() {
  session.abort()
  session = new AbortController()
}
function wire() {
  if (wired) return
  wired = true
  window.addEventListener(SIGNED_OUT, endSession)
  onIdentityReset(endSession)
}

/**
 * The session's identity, credential and language routes, whatever the method, matched on the
 * path's canonical form (`canonical`) under `apiBase`. The server routes on the raw path itself
 * (case-sensitive), so this is defense in depth against a proxy that decodes and normalizes.
 */
const REFUSED = /^\/(locale|impersonation|oauth\/authorize|tokens)(\/|$)/i

/**
 * The decoded path as a proxy that decodes and normalizes would forward it: `\` is
 * `/`, a segment's `;` parameters are dropped, empty and `.` segments too, and `..` is resolved, so
 * `/api/x%2F..%2Ftokens` is `/api/tokens`.
 */
function canonical(path: string): string {
  const segments: string[] = []
  for (const part of path.replace(/\\/g, '/').split('/')) {
    const segment = part.split(';')[0]
    if (segment === '..') segments.pop()
    else if (segment && segment !== '.') segments.push(segment)
  }
  return `/${segments.join('/')}`
}

const invalid = () => new HostError('invalid_path')

/** A path that starts with one `/` and holds no `\`. */
const rooted = (path: unknown): path is string => typeof path === 'string' && path.startsWith('/') && !path.startsWith('//') && !path.includes('\\')

/** `path` under `apiBase` after normalization: its pathname relative to `apiBase`, and its query. */
function confine(path: unknown): { relative: string; search: string } {
  // `URL` strips tabs and newlines, so a control character is refused before it parses.
  // eslint-disable-next-line no-control-regex
  if (!rooted(path) || /[\u0000-\u001f\u007f]/.test(path)) throw invalid()
  const base = bootstrap.apiBase.replace(/\/+$/, '')
  let url: URL
  try {
    url = new URL(base + path, window.location.origin)
  } catch {
    throw invalid()
  }
  // A raw empty segment (`//`) is refused, so a proxy that merges slashes can't turn `//tokens` into `/tokens`.
  if (url.origin !== window.location.origin || !url.pathname.startsWith(`${base}/`) || url.pathname.includes('//')) throw invalid()
  const relative = url.pathname.slice(base.length)
  let decoded: string
  try {
    decoded = decodeURIComponent(relative)
  } catch {
    throw invalid()
  }
  // Resolved with `apiBase`, so a `..` can't step out of it; and also cut at a
  // decoded `?`, `#` or control character, which a decoding proxy may end the path at.
  // eslint-disable-next-line no-control-regex
  for (const form of [decoded, decoded.split(/[?#\u0000-\u001f\u007f]/)[0]]) {
    const whole = canonical(base + form)
    if (!`${whole}/`.startsWith(`${base}/`) || REFUSED.test(whole.slice(base.length))) throw invalid()
  }
  return { relative, search: url.search }
}

/** The caller's headers, minus the identity and CSRF headers backroom sets itself. */
function callerHeaders(given: HeadersInit | undefined): Record<string, string> {
  const headers: Record<string, string> = {}
  new Headers(given).forEach((value, name) => {
    if (name === 'x-backroom-identity' || name === 'x-xsrf-token') return
    headers[name === 'accept' ? 'Accept' : name === 'content-type' ? 'Content-Type' : name] = value
  })
  return headers
}

/** `host.api`: a request to the panel's API under the page's identity, aborted with the mount. */
async function api(lifetime: AbortSignal, path: string, init: RequestInit = {}): Promise<Response> {
  const { relative, search } = confine(path)
  const method = String(init.method ?? 'GET').toUpperCase()
  if (!/^(?:GET|HEAD|POST|PUT|PATCH|DELETE)$/.test(method)) throw invalid()
  const headers = callerHeaders(init.headers)
  if (typeof init.body === 'string' && !headers['Content-Type']) headers['Content-Type'] = 'application/json'
  const started = currentGeneration()
  const signals = [init.signal, lifetime, session.signal].filter((signal): signal is AbortSignal => Boolean(signal))
  const response = await rawRequest(method, relative + search, { headers, body: init.body ?? undefined, signal: AbortSignal.any(signals), redirect: 'error' })
  await hostReply(method, relative, init.body, response, started)
  return response
}

/** `host.navigate`: a path under `webPath`, through the router (an unsaved form still asks). */
function navigate(path: string) {
  // eslint-disable-next-line no-control-regex
  if (!rooted(path) || /[\u0000- \u007f]/.test(path)) throw invalid()
  const base = bootstrap.webPath.replace(/\/+$/, '')
  let url: URL
  try {
    url = new URL(base + path, window.location.origin)
  } catch {
    throw invalid()
  }
  if (url.origin !== window.location.origin || !(url.pathname === base || url.pathname.startsWith(`${base}/`))) throw invalid()
  routerNavigate(`${url.pathname.slice(base.length) || '/'}${url.search}${url.hash}`)
}

const TONES = new Set<ToastTone>(['neutral', 'info', 'positive', 'warning', 'critical'])

/** `host.toast`: text only, trimmed and capped at 300 characters. */
function toast(opts: ToastOptions) {
  const message = String(opts?.message ?? '').trim().slice(0, 300)
  if (!message) return
  toastOutside({ tone: opts.tone && TONES.has(opts.tone) ? opts.tone : 'neutral', title: message })
}

/** One frozen host per mounted element; never global. */
export function createHost(lifetime: AbortSignal, { tag, page = null, field }: Omit<HostScope, 'lifetime'>): BackroomHostV1 | FieldHostV1 {
  if (__BACKROOM_TEST__) counts.hosts++
  wire()
  built = true
  const scope: HostScope = { lifetime, tag, page, field }
  const core: BackroomHostV1 | FieldHostV1 = {
    abi: 1,
    api: (path: string, init?: RequestInit) => api(lifetime, path, init),
    navigate,
    toast,
    nonce: pageNonce(),
    stylesheets: declaration(tag)?.stylesheets ?? Object.freeze([]),
    adoptedStyleSheets: adoptedSheets(tag),
    ...(field ? { upload: (file: File) => field.upload(file) } : {}),
    ...modalMembers(scope),
  }
  return Object.freeze({ ...core, ...Object.fromEntries(added.map(([name, build]) => [name, build(scope)])) })
}
