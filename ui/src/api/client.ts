import { afterWrite, currentGeneration, currentSession, deny, forgetAll, type Gone, invalidateWhere, onGeneration, revalidate, setDependencies, setRevision } from '../lib/data'
import { serverText, t } from '../i18n'
import { translateManifest } from '../i18n/manifest'
import type { ApiErrorBody, Bootstrap, Manifest, UploadReceipt } from './types'
import { parse } from './paths'
import { exactJson, parseExact } from './exact'

export { ExactInteger, exactJson, integerOrNumber, parseExact } from './exact'

/**
 * The panel's settings, from the shell's `<script type="application/json" id="backroom-bootstrap">`
 * (data, not code, so the page runs under a strict Content Security Policy).
 */
export const bootstrap: Bootstrap = JSON.parse(document.getElementById('backroom-bootstrap')?.textContent || '{}')

/** The panel's id, which scopes its browser storage. */
export const panelId = (): string => bootstrap.panel || 'main'

/** `backroom:{panel}:{name}`: a storage key of this panel alone. */
export const panelKey = (name: string): string => `backroom:${panelId()}:${name}`

export class ApiError extends Error {
  readonly status: number
  readonly body: ApiErrorBody
  /** The whole response body: a failing `/widgets/{id}` answers with its item envelope. */
  readonly payload: unknown
  /** A 401 or 403 to a request that was still current: the cache handled it as a denial. */
  deniedLive = false
  /**
   * A speculative read's live 401 or 403, held instead of handled: a navigation that
   * adopted the read handles it as its own (`adoptDenial`); unadopted, it changes nothing.
   */
  deferred?: { key?: string; recovery?: boolean }

  /** `body` as the server sent it: `body` holds its messages in the active language. */
  readonly sent: ApiErrorBody

  constructor(status: number, body: ApiErrorBody, payload?: unknown) {
    const shown = localized(body)
    super(shown.message)
    this.status = status
    this.sent = body
    this.body = shown
    this.payload = payload
  }
}

/** `body` with its message, field messages and path messages in the active language. */
function localized(body: ApiErrorBody): ApiErrorBody {
  const fields = body.fields
    ? Object.fromEntries(
        Object.entries(body.fields).map(([field, messages]) => [field, messages.map((message, index) => {
          const keyed = body.field_keys?.[field]?.[index]
          return serverText(message, keyed?.key, keyed?.params)
        })]),
      )
    : undefined
  return {
    ...body,
    message: serverText(body.message, body.key, body.params),
    fields,
    paths: body.paths?.map((path) => ({ ...path, message: serverText(path.message, path.key, path.params) })),
  }
}

/** The header every session request carries the identity it was built for in. */
const IDENTITY_HEADER = 'X-Backroom-Identity'

/** The identity header for this page's identity (none on a panel that renders no identity). */
export function identityHeaders(): Record<string, string> {
  return bootstrap.identity ? { [IDENTITY_HEADER]: bootstrap.identity } : {}
}

/**
 * `url` with `?identity=` when it is a session API URL the browser loads itself (an image, a
 * download): the server refuses it once the identity changed. Other URLs are returned as they are.
 */
export function withIdentity(url: string): string
export function withIdentity(url: string | null | undefined): string | null | undefined
export function withIdentity(url: string | null | undefined): string | null | undefined {
  if (!url || !bootstrap.identity) return url
  let parsed: URL
  try {
    parsed = new URL(url, window.location.href)
  } catch {
    return url
  }
  const base = new URL(bootstrap.apiBase, window.location.href)
  if (parsed.origin !== base.origin || !(parsed.pathname === base.pathname || parsed.pathname.startsWith(`${base.pathname}/`))) return url
  if (parsed.searchParams.has('identity')) return url
  const [path, hash = ''] = url.split('#', 2)
  return `${path}${path.includes('?') ? (path.endsWith('?') || path.endsWith('&') ? '' : '&') : '?'}identity=${encodeURIComponent(bootstrap.identity)}${hash ? `#${hash}` : ''}`
}

/** The channel tabs of this panel announce identity changes on. */
const CHANNEL = 'backroom'
let channel: BroadcastChannel | null | undefined

function identityChannel(): BroadcastChannel | null {
  if (channel === undefined) channel = typeof BroadcastChannel === 'function' ? new BroadcastChannel(CHANNEL) : null
  return channel
}

/** Leaves the page: reloads it, or opens `to`. The test build counts these (jsdom can't navigate). */
export function reloadPage(to?: string) {
  if (__BACKROOM_TEST__) {
    const counted = window as unknown as { __backroomReloads?: number; __backroomNavigations?: string[] }
    counted.__backroomReloads = (counted.__backroomReloads ?? 0) + 1
    if (to) (counted.__backroomNavigations ??= []).push(to)
  } else if (to) window.location.assign(to)
  else window.location.reload()
}

let resetting = false

/**
 * The identity changed (this tab started or stopped viewing as someone, or the server
 * said `identity_changed`). Nothing read for the old identity is kept, the other tabs are told
 * (`next`, when known), and the page loads again (`to`, or this page).
 */
export function resetIdentity(next?: string, to?: string) {
  if (resetting) return
  resetting = true
  forgetAll()
  forgetSchema()
  if (next) {
    try {
      identityChannel()?.postMessage({ apiBase: bootstrap.apiBase, identity: next })
    } catch {
      // Other tabs still find out from their next request's 409.
    }
  }
  reloadPage(to)
}

/** The tab's stored `/schema`: never reused across identities or sessions. */
export function forgetSchema() {
  try {
    sessionStorage.removeItem(SCHEMA_KEY)
  } catch {
    // Storage is a convenience.
  }
}

/**
 * Other tabs of this panel reload when one announces a different identity, and a page
 * restored from the back-forward cache revalidates. Returns the cleanup.
 */
export function watchIdentity(): () => void {
  const onMessage = (event: MessageEvent) => {
    const data = event.data as { apiBase?: string; identity?: string; ended?: string; return?: string | null } | null
    if (data?.apiBase !== bootstrap.apiBase) return
    // A cross view stopped in another tab. Only a tab showing that view follows it back
    // (to the source panel, else where it came from, else here); a newer view or an ordinary tab
    // of this panel stays.
    if (data.ended !== undefined) {
      if (data.ended === bootstrap.identity) resetIdentity(undefined, sameOriginPath(data.return) ?? sameOriginPath(viewFrom) ?? undefined)
      return
    }
    if (data.identity && data.identity !== bootstrap.identity) resetIdentity()
  }
  const onShow = (event: PageTransitionEvent) => {
    if (event.persisted) resetIdentity()
  }
  const listening = identityChannel()
  listening?.addEventListener('message', onMessage)
  window.addEventListener('pageshow', onShow)
  return () => {
    listening?.removeEventListener('message', onMessage)
    window.removeEventListener('pageshow', onShow)
  }
}

/** Dispatched on `window` when a change is refused because viewing as someone is read-only. */
export const READ_ONLY_REFUSED = 'backroom:read-only-refused'

function announceReadOnly(status: number, payload: { error?: { key?: string } } | null | undefined) {
  if (status === 403 && payload?.error?.key === 'impersonation.read_only') window.dispatchEvent(new Event(READ_ONLY_REFUSED))
}

/**
 * laravel-rust 0.3: a write whose CSRF token the session no longer accepts answers `403` with
 * `X-CSRF-Error: token-mismatch`. The page is stale (its session expired or changed), not refused:
 * it denies, revalidates and announces nothing, and its error asks for a reload (`pageExpired`).
 */
export const tokenMismatch = (response: Response): boolean => response.headers.get('x-csrf-error') === 'token-mismatch'

/** A token mismatch's error, in place of the server's body. */
const pageExpired = (): ApiErrorBody => ({ code: 'page_expired', key: 'shell.page_expired', message: t('shell.page_expired') })

/** The panel serves another API version than this page was built for (`404 api_version`): stale like an expired page, so it asks for a reload and never retries. */
const moved = (status: number, payload: any): boolean => status === 404 && payload?.error?.code === 'api_version'

/** Whether a reply is `409 identity_changed`. */
function identityChanged(status: number, payload: { error?: { code?: string } } | null | undefined): boolean {
  return status === 409 && payload?.error?.code === 'identity_changed'
}

/**
 * On `409 identity_changed`, starts over as the current identity. An ended
 * view of this panel from another names the way back (`error.return`), opened instead.
 */
function followIdentity(status: number, payload: { error?: { code?: string; return?: unknown } } | null | undefined) {
  if (identityChanged(status, payload)) resetIdentity(undefined, wayBack(payload))
}

/**
 * Where a `409 identity_changed` sends this screen. The server includes `error.return`
 * only when it matched the screen to a view of this panel that ended: the screen then goes back
 * where that view came from (the view's own `from.url` when the server names no panel). Without
 * it, the screen starts over here.
 */
export function wayBack(payload: { error?: { return?: unknown } } | null | undefined): string | undefined {
  const error = payload?.error
  if (!error || typeof error !== 'object' || !('return' in error)) return undefined
  return sameOriginPath(error.return) ?? sameOriginPath(viewFrom) ?? undefined
}

/**
 * `to` when it is a path on this page's own origin; `null` otherwise (`//evil`, `/\evil`,
 * an absolute URL, anything not a string).
 */
export function sameOriginPath(to: unknown): string | null {
  if (typeof to !== 'string' || !to.startsWith('/')) return null
  try {
    return new URL(to, window.location.origin).origin === window.location.origin ? to : null
  } catch {
    return null
  }
}

/** Where the admin viewing this panel from another came from (`actor.impersonation.from.url`). */
let viewFrom: string | null = null

/** The page the admin started viewing as someone from, for Stop. */
const RETURN_KEY = panelKey('impersonation-return')

/**
 * `POST` or `DELETE /impersonation`: the new identity. Not through `request`, whose write path
 * would refetch what is mounted under the identity that just ended.
 */
async function switchRequest(
  method: 'POST' | 'DELETE',
  body?: unknown,
): Promise<{ identity: string; return?: string | null; panel?: string; url?: string; api_base?: string }> {
  const token = xsrfToken()
  const response = await fetch(`${bootstrap.apiBase}/impersonation`, {
    method,
    credentials: 'same-origin',
    headers: { Accept: 'application/json', ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}), ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
    body: body === undefined ? undefined : exactJson(body),
  })
  const payload = parseJson(await response.text())
  followIdentity(response.status, payload)
  if (response.status === 401) {
    deny(401)
    endSession()
  }
  // A token mismatch is a stale page, not a refusal to view as someone: it asks for a reload.
  if (!response.ok) throw new ApiError(response.status, tokenMismatch(response) ? pageExpired() : (payload.error ?? { code: 'http_error', message: response.statusText }), payload)
  return payload as { identity: string; return?: string | null; panel?: string; url?: string; api_base?: string }
}

/** Starts viewing the panel as the person with user record `recordId`, then reloads to the home page. */
export async function startImpersonation(recordId: string): Promise<void> {
  const reply = await switchRequest('POST', { record_id: recordId })
  try {
    sessionStorage.setItem(RETURN_KEY, window.location.pathname + window.location.search)
  } catch {
    // Stop falls back to the home page.
  }
  resetIdentity(reply.identity, bootstrap.webPath)
}

/**
 * Starts viewing panel `panel` as the person with user record `recordId` (read-only),
 * then opens that panel. This tab's own identity doesn't change.
 */
export async function startCrossImpersonation(recordId: string, panel: string): Promise<void> {
  const reply = await switchRequest('POST', { record_id: recordId, panel })
  const target = reply.panel ?? panel
  try {
    // The way back, kept by the panel viewed: Stop there returns here.
    sessionStorage.setItem(`backroom:${target}:impersonation-return`, JSON.stringify({ path: window.location.pathname + window.location.search, identity: reply.identity }))
  } catch {
    // Stop falls back to the reply's way back.
  }
  try {
    // That panel's open tabs reload as the view.
    identityChannel()?.postMessage({ apiBase: reply.api_base, identity: reply.identity })
  } catch {
    // They find out from their next request's 409.
  }
  reloadPage(reply.url)
}

/** The stored way back: a path (this panel's own view) or `{ path, identity }` (a view from another panel). */
function storedReturn(): { path: string; identity?: string } | null {
  try {
    const raw = sessionStorage.getItem(RETURN_KEY)
    if (!raw) return null
    if (!raw.startsWith('{')) return { path: raw }
    const parsed = JSON.parse(raw) as { path?: unknown; identity?: unknown }
    return typeof parsed.path === 'string' ? { path: parsed.path, identity: typeof parsed.identity === 'string' ? parsed.identity : undefined } : null
  } catch {
    return null
  }
}

/**
 * Stops viewing as someone, then reloads to the page it started from. A `409` reloads too.
 * A view from another panel (`from`) goes back there instead, and the other tabs showing
 * the same view follow.
 */
export async function stopImpersonation(from?: { url: string } | null): Promise<void> {
  const stored = storedReturn()
  const ended = bootstrap.identity
  // A failed Stop keeps the page to return to, for the next try.
  const reply = await switchRequest('DELETE')
  try {
    sessionStorage.removeItem(RETURN_KEY)
  } catch {
    // It is overwritten by the next start.
  }
  if (!from) {
    const back = stored && !stored.identity ? sameOriginPath(stored.path) : null
    resetIdentity(reply.identity, back ?? bootstrap.webPath)
    return
  }
  forgetAll()
  forgetSchema()
  try {
    identityChannel()?.postMessage({ apiBase: bootstrap.apiBase, identity: reply.identity, ended, return: reply.return ?? null })
  } catch {
    // The other tabs find their way back on their next request.
  }
  const back = (stored?.identity && stored.identity === ended ? sameOriginPath(stored.path) : null) ?? sameOriginPath(reply.return) ?? sameOriginPath(from.url)
  resetIdentity(undefined, back ?? undefined)
}

/**
 * Before signing out, ends every view of the session (this panel's own, and those of
 * the panels it views as someone in). Best effort: the identity after, or `null`.
 */
export async function stopAllImpersonation(): Promise<string | null> {
  const token = xsrfToken()
  try {
    const reply = await fetch(`${bootstrap.apiBase}/impersonation`, {
      method: 'DELETE',
      credentials: 'same-origin',
      headers: { Accept: 'application/json', 'Content-Type': 'application/json', ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}) },
      body: JSON.stringify({ all: true }),
    })
    if (!reply.ok) return reply.status === 409 ? '' : null
    return String(JSON.parse(await reply.text()).identity ?? '')
  } catch {
    return null
  }
}

/**
 * The consent API, with the page's own query passed on unchanged. Its own fetch, not
 * `request`: a `403` here is the request's answer (with its Cancel redirect), never a denial that
 * clears the cache. A `401` signs out as anywhere. `expired`: a token mismatch (`tokenMismatch`),
 * whose `payload` is the page-expired error.
 */
export async function oauthAuthorize(method: 'GET' | 'POST', search: string, body?: unknown): Promise<{ status: number; payload: any; expired: boolean }> {
  const token = xsrfToken()
  const response = await fetch(`${bootstrap.apiBase}/oauth/authorize${search}`, {
    method,
    credentials: 'same-origin',
    headers: { Accept: 'application/json', ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}), ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
    body: body === undefined ? undefined : exactJson(body),
  })
  const expired = tokenMismatch(response)
  const payload = expired ? { error: pageExpired() } : parseJson(await response.text())
  followIdentity(response.status, payload)
  if (response.status === 401) {
    deny(401)
    endSession()
  }
  return { status: response.status, payload, expired }
}

/** Whether `error` is the generic validation failure (its fields say what's wrong). */
export const isGenericInvalid = (error: ApiError) => error.sent.key === 'error.validation_failed'

/** The CSRF token Laravel's `PreventRequestForgery` puts in the (non-HttpOnly) `XSRF-TOKEN` cookie. */
export function xsrfToken(): string | undefined {
  const match = document.cookie.split('; ').find((cookie) => cookie.startsWith('XSRF-TOKEN='))
  return match ? decodeURIComponent(match.slice('XSRF-TOKEN='.length)) : undefined
}

/** Whether a request is still current when its denial lands, and the cache key it reads (the cache's own reads). */
export interface RequestGuard {
  current: () => boolean
  key?: string
  /** Part of a denial's recovery pass: its 403 is recorded, never another clear. */
  recovery?: boolean
  /**
   * A hover-intent preload. A 401 or 403 neither denies nor signs out (it is held on the
   * error for an adopter), and no read-only notice shows; a `409 identity_changed` still follows the
   * identity fence.
   */
  speculative?: boolean
}

/** `keepalive` lets a small write outlive the page (a full-page navigation that follows it). */
/**
 * `resource`: the resource a write outside `/resources/…` touches (a page section's
 * save), for `afterWrite` and a `403`'s `revalidate`.
 */
/**
 * The last tagged reply of each item route, by path, within one cache generation: a read
 * of the same path sends its tag, and a `304` answers with that reply under the new computed time.
 * The tag covers the caller and the identity, so a stored reply never serves anyone else.
 */
const tagged = new Map<string, { etag: string; payload: unknown; generation: number; seq: number }>()
/** Requests in start order: a late reply never replaces the tag of a request that started after it. */
let requestSeq = 0
// A sign-out, denial or identity change drops them at once, so no earlier identity's reply stays in memory.
onGeneration(() => tagged.clear())
const TAGGED_MAX = 200

/** The tag's path: a Refresh's one-shot `fresh=1` reads the same item, so it shares the tag. */
function tagPath(path: string): string {
  const [base, query = ''] = path.split('?')
  const kept = query.split('&').filter((pair) => pair !== '' && pair !== 'fresh=1')
  return kept.length ? `${base}?${kept.join('&')}` : base
}

function remember(path: string, etag: string | null, payload: unknown, generation: number, seq: number) {
  // A reply from an older generation (a sign-out, denial or identity change since) touches nothing.
  if (generation !== currentGeneration()) return
  const key = tagPath(path)
  // Nor does one whose request started before the stored tag's (it landed late).
  const stored = tagged.get(key)
  if (stored && stored.seq > seq) return
  tagged.delete(key)
  if (opaqueTag(etag) === null) return
  tagged.set(key, { etag: etag as string, payload, generation, seq })
  if (tagged.size > TAGGED_MAX) tagged.delete(tagged.keys().next().value as string)
}

/** A `304`'s reply: the stored one, its item's `computed_at` and `cached` from the headers. */
function unchanged(payload: unknown, response: Response): unknown {
  const item = (payload as { data?: Record<string, unknown> } | null)?.data
  if (!item || typeof item !== 'object' || Array.isArray(item)) return payload
  const computedAt = response.headers.get('x-backroom-computed-at')
  const cached = response.headers.get('x-backroom-cached')
  return {
    ...(payload as object),
    data: { ...item, ...(computedAt ? { computed_at: computedAt } : {}), ...(cached !== null ? { cached: cached === 'true' } : {}) },
  }
}

/** What [`rawRequest`] sends besides the method and path. */
export interface RawInit extends Omit<RequestInit, 'method' | 'headers' | 'credentials'> {
  /** The caller's headers; the identity header and `X-XSRF-TOKEN` always win over them. */
  headers?: Record<string, string>
}

/**
 * The fetch prologue of every session API request: `Accept: application/json` unless the
 * caller set one, the caller's headers, then the page's identity and the CSRF token, which a caller
 * can't override; same-origin credentials; the rest of `init` as given. It reads no body and handles
 * no status: `request` and `host.api` each apply their own rules to the `Response`.
 */
export function rawRequest(method: string, path: string, init: RawInit = {}): Promise<Response> {
  const headers: Record<string, string> = { Accept: 'application/json', ...init.headers, ...identityHeaders() }
  const token = xsrfToken()
  if (token) headers['X-XSRF-TOKEN'] = token
  return fetch(bootstrap.apiBase + path, { ...init, method, headers, credentials: 'same-origin' })
}

/** Whether `method` `path` is a dry run: a read, whatever its method. */
const isDryRun = (method: string, path: string) => parse.dryRun(method, path) || parse.evaluation(method, path)

// Keep review metadata off the submitted fields, audit values and action hash.
export const formDays = new WeakMap<object, string>()
function formHeaders(body: unknown): Record<string, string> {
  const day = body && typeof body === 'object' ? formDays.get(body) : undefined
  return day ? { 'Backroom-Form-Today': day } : {}
}

/**
 * A successful write's one path through the cache: its own keys (`ownKeys`),
 * else `afterWrite` for its resource (`resource`, else the path's) and `WRITTEN`. Nothing for a read,
 * a dry run, or a write that started (`started`) in another session. One that lands after only the
 * person's rights changed, or after another read was denied, counts: the page was read again
 * meanwhile, perhaps before the write happened.
 */
export function noteWrite(method: string, path: string, body: unknown, reply: unknown, started: number, resource?: string) {
  if (method === 'GET' || method === 'HEAD' || isDryRun(method, path) || started < currentSession()) return
  const cancelled = method === 'POST' ? captured(/^\/runs\/([^/?]+)\/cancel$/, path) : undefined
  const own = ownKeys(method, path, cancelled, reply)
  if (own) return void invalidateWhere(own)
  afterWrite(resource ?? parse.resourceOf(path) ?? null, gone(method, path, body, reply))
  window.dispatchEvent(new Event(WRITTEN))
}

/**
 * `host.api`'s status rules for a `Response` from `rawRequest`, which the caller then gets
 * unread: a `401` signs out; a `409 identity_changed` follows the identity; a read-only refusal is
 * announced (never a dry run's, which is a read); a write's `403` under `/resources/{slug}` re-checks that resource in place (never a
 * denial, a generation bump or a cleared cache); a `2xx` write takes `noteWrite`. `path` is relative
 * to `apiBase`, without its query; `body` is what was sent (a JSON string is parsed for `gone`).
 */
export async function hostReply(method: string, path: string, body: unknown, response: Response, started: number): Promise<void> {
  if (response.status === 401) {
    deny(401)
    endSession()
  }
  const expired = tokenMismatch(response)
  // A dry run is a read: its refusal is the element's to show, never the read-only toast.
  const dryRun = isDryRun(method, path)
  if ((response.status === 409 || response.status === 403) && !expired) {
    const payload = parseJson(await response.clone().text())
    followIdentity(response.status, payload)
    if (!dryRun) announceReadOnly(response.status, payload)
  }
  const write = method !== 'GET' && method !== 'HEAD' && !dryRun
  if (!write) return
  const slug = parse.resourceOf(path)
  if (response.status === 403 && !expired && slug && currentGeneration() === started) revalidate(slug)
  if (!response.ok) return
  let sent: unknown
  try {
    sent = typeof body === 'string' ? parseExact(body) : undefined
  } catch {
    // A body that doesn't parse counts as none.
  }
  const reply = response.status === 204 ? undefined : parseJson(await response.clone().text())
  noteWrite(method, path, sent, reply, started)
}

export async function request<T>(method: string, path: string, body?: unknown, extra: Record<string, string> = {}, signal?: AbortSignal, guard?: RequestGuard, keepalive = false, resource?: string): Promise<T> {
  // A request is current while the cache generation it started in lasts (no sign-out, denial or
  // identity change since); the cache's reads also check their key's epoch.
  const started = currentGeneration()
  const seq = ++requestSeq
  const current = guard?.current ?? (() => currentGeneration() === started)
  const known = method === 'GET' ? tagged.get(tagPath(path)) : undefined
  const tag = known && known.generation === started ? known : undefined
  const headers: Record<string, string> = { ...(tag ? { 'If-None-Match': tag.etag } : {}), ...extra }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  let response = await rawRequest(method, path, { headers, body: body === undefined ? undefined : exactJson(body), signal, keepalive })
  // A 304 reuses the stored reply only when it names its tag (`sameTag`). Any other is read once
  // more without the tag, and the stored one is dropped; a 304 to that read fails below.
  if (response.status === 304 && tag && !sameTag(response.headers.get('etag'), tag.etag)) {
    if (tagged.get(tagPath(path)) === tag) tagged.delete(tagPath(path))
    const plain = { ...headers }
    delete plain['If-None-Match']
    response = await rawRequest(method, path, { headers: plain, body: body === undefined ? undefined : exactJson(body), signal, keepalive })
  } else if (response.status === 304 && tag) {
    return unchanged(tag.payload, response) as T
  }
  // A successful write in this tab takes one path through the cache: replies in flight for what it
  // touched are dropped and what is mounted refetches (that resource's lists, counts, records and
  // metrics, or every resource's for a write outside one such as an approval decision, and the
  // sidebar's badges). What isn't cached follows WRITTEN: the approvals count, and the assistant's
  // cards of requests that still wait (how a decided one ended comes through `onOutcome`).
  // A write that started before a sign-out or under another session refreshes, drops and
  // announces nothing when it lands: the cache it would touch belongs to someone else.
  // A dry run is a read; a cancel, a notice marked read and a queued run's receipt refresh
  // only their own keys (never `afterWrite`, never `WRITTEN`).
  const dryRun = isDryRun(method, path)
  const cancelled = method === 'POST' ? captured(/^\/runs\/([^/?]+)\/cancel$/, path) : undefined
  const wrote = (reply?: unknown) => noteWrite(method, path, body, reply, started, resource)
  if (response.status === 204) {
    wrote()
    // A soft delete names its trash: an Undo restores this deletion only, and the header
    // comes only when the actor may restore the record.
    return { trashedAt: response.headers.get('Backroom-Trashed-At') } as T
  }
  const payload = parseJson(await response.text())
  // Only a current read's denial clears the cache (a late 403 from an older identity touches
  // nothing); a 403 restarts the other mounted reads, a 401 signs out for good. A write's 403 is
  // that write's own refusal (a field it may not set, a rule, a record it can't act on): the form
  // or dialog shows it and keeps its input, so it bumps no generation and clears nothing.
  // It may still mean the actor's access changed, so the resource's mounted reads check
  // once, in place (`revalidate`); a read that is now denied takes the read's own path above. A
  // token mismatch's 403 is none of these (`tokenMismatch`).
  const expired = tokenMismatch(response)
  const refused = response.status === 403 && !expired
  const live = (response.status === 401 || (refused && method === 'GET')) && current()
  const speculative = Boolean(guard?.speculative)
  if (live && !speculative) {
    deny(response.status, guard?.key, guard?.recovery)
    if (response.status === 401) endSession()
  }
  const slug = resource ?? parse.resourceOf(path)
  if (refused && method !== 'GET' && !dryRun && slug && current()) revalidate(slug)
  // A refused cancel (403, or 409 once the run ended) re-reads that run, once, in place.
  if ((refused || response.status === 409) && cancelled && current()) void invalidateWhere(isRun(cancelled))
  // Built for an identity that no longer holds: start over as the current one.
  followIdentity(response.status, payload)
  // A dry run (opened with its dialog) shows its refusal in place, without the toast.
  if (!dryRun && !speculative) announceReadOnly(response.status, payload)
  if (!response.ok) {
    // An item's own failure arrives as its envelope (`{ data: ItemResult }` carrying `error`).
    const error = new ApiError(response.status, expired || moved(response.status, payload) ? pageExpired() : (payload.error ?? payload.data?.error ?? { code: 'http_error', message: response.statusText }), payload)
    error.deniedLive = live && !speculative
    if (live && speculative) error.deferred = { key: guard?.key, recovery: guard?.recovery }
    throw error
  }
  wrote(payload)
  if (method === 'GET') remember(path, response.headers.get('etag'), payload, started, seq)
  return payload as T
}

/**
 * A speculative read's held 401 or 403, handled now by the navigation (or mount) that
 * adopted it, as if the read were its own: `deny`, and `SIGNED_OUT` for a 401. Nothing when the
 * read is no longer `current` (an identity change or a write since).
 */
export function adoptDenial(error: unknown, current: () => boolean) {
  if (!(error instanceof ApiError) || !error.deferred || !current()) return
  const { key, recovery } = error.deferred
  error.deferred = undefined
  deny(error.status, key, recovery)
  if (error.status === 401) endSession()
  error.deniedLive = true
}

/**
 * The records a successful write removed from the live set: a `DELETE` of one record (to
 * trash, or for good), or a completed `@force_delete`, run directly or by approving its request
 * (gone from trash too). Their own record keys are dropped instead of refetched, so no read that
 * must answer 404 is sent.
 */
function gone(method: string, path: string, body: unknown, reply: unknown): Gone | undefined {
  const record = parse.deletedRecord(method, path)
  if (record !== undefined) return { ids: [record], trash: false }
  if (parse.forceDelete(method, path) && (reply as { status?: string } | undefined)?.status === 'completed') {
    const ids = (body as { target_ids?: unknown[] } | undefined)?.target_ids ?? []
    return { ids: ids.map(String), trash: true }
  }
  const approved = (reply as { data?: { action_name?: string; status?: string; resource_slug?: string; target_ids?: unknown[] } } | undefined)?.data
  if (method === 'POST' && /^\/approvals\/[^/?]+\/approve$/.test(path) && approved?.action_name === '@force_delete' && approved.status === 'executed' && approved.resource_slug) {
    return { slug: approved.resource_slug, ids: (approved.target_ids ?? []).map(String), trash: true }
  }
  return undefined
}

/** A path segment `pattern` captures, decoded: cache keys hold ids as they are, paths encode them. */
function captured(pattern: RegExp, path: string): string | undefined {
  const segment = pattern.exec(path)?.[1]
  if (segment === undefined) return undefined
  try {
    return decodeURIComponent(segment)
  } catch {
    return segment
  }
}

const isRun = (id: string) => (key: readonly string[]) => key[0] === 'run' && key[2] === id
const inboxOrNotices = (key: readonly string[]) => key[0] === 'inbox' || key[0] === 'notifications'

/**
 * The keys a write outside a resource's rows touches, or `null` for the ordinary path
 * (`afterWrite`): a cancel its run, the runs lists and the inbox; a notice marked read the notices,
 * the inbox and its run (whose `notification_id` is stale); read-all the runs it names (every run
 * page when it names none); a queued run's receipt the runs lists and the inbox (the resource's
 * keys follow when the run finishes, `lib/runs.ts`).
 */
function ownKeys(method: string, path: string, cancelled: string | undefined, reply: unknown): ((key: readonly string[]) => boolean) | null {
  if (method !== 'POST') return null
  if (cancelled) return (key) => isRun(cancelled)(key) || key[0] === 'runs' || key[0] === 'inbox'
  const data = (reply as { data?: { run_id?: string | null; run_ids?: string[] } } | undefined)?.data
  if (/^\/notifications\/read-all$/.test(path)) {
    const ids = data?.run_ids ?? []
    return (key) => inboxOrNotices(key) || (key[0] === 'run' && (!ids.length || ids.includes(key[2])))
  }
  if (/^\/notifications\/[^/?]+\/read$/.test(path)) return (key) => inboxOrNotices(key) || (Boolean(data?.run_id) && isRun(data!.run_id!)(key))
  if (parse.action(path) && typeof (reply as { run_id?: unknown } | undefined)?.run_id === 'string') {
    return (key) => key[0] === 'runs' || key[0] === 'inbox'
  }
  return null
}

/** What a `DELETE` answers: the trash marker of a soft delete the actor may undo (`null` otherwise). */
export interface DeleteResult {
  trashedAt: string | null
}

function parseJson(text: string): any {
  try {
    return parseExact(text)
  } catch {
    return {}
  }
}

/** Dispatched on `window` when the API says the session has ended. */
export const SIGNED_OUT = 'backroom:signed-out'

/** The session ended in this tab (a `401`). Kept, since the app may not be listening yet. */
let sessionEnded = false

/** Whether a reply said the session has ended: the app shows its sign-in screen. */
export const sessionHasEnded = () => sessionEnded

/**
 * A reply said the session has ended. Recorded where it is found, not only announced: the first
 * screen's reads start before the app mounts, and an early `401` must still end on the sign-in
 * screen, with nothing read under the session left in this tab's storage.
 */
function endSession() {
  sessionEnded = true
  forgetSchema()
  window.dispatchEvent(new Event(SIGNED_OUT))
}

/** `If-Match` for a write that must fail (`409 record_changed`) if the record moved past `version`. */
const ifMatch = (version?: string | null): Record<string, string> => (version ? { 'If-Match': `"${version}"` } : {})

/** Whether a failed write lost a race: the record changed since its version was read. */
export function recordChanged(reason: unknown): boolean {
  return reason instanceof ApiError && reason.status === 409 && reason.body.code === 'record_changed'
}

/**
 * Dispatched on `window` after a successful write in this tab, so the approvals count refreshes.
 * Cached data refreshes through `afterWrite` alone; `APPROVALS_CHANGED` is for changes that are not
 * this tab's writes (a request that expired, a decision whose reply failed). What a decision made of
 * its request goes to whoever shows it through `onOutcome` (`lib/approvals.ts`).
 */
export const WRITTEN = 'backroom:written'

export const api = {
  get: <T>(path: string, signal?: AbortSignal) => request<T>('GET', path, undefined, {}, signal),
  post: <T>(path: string, body?: unknown, keepalive?: boolean, form = body, headers: Record<string, string> = {}) => request<T>('POST', path, body ?? {}, { ...formHeaders(form), ...headers }, undefined, undefined, keepalive),
  patch: <T>(path: string, body: unknown, version?: string | null, resource?: string) => request<T>('PATCH', path, body, { ...formHeaders(body), ...ifMatch(version) }, undefined, undefined, false, resource),
  delete: (path: string, version?: string | null) => request<DeleteResult>('DELETE', path, undefined, ifMatch(version)),
}

/**
 * `POST /uploads`, multipart with its text parts first (`resource`, `field`, then
 * `file`) and the XSRF header. It touches no cache key: nothing changes until the write that
 * consumes the token. A `403` is this upload's own error (or a stale page's, `tokenMismatch`), never
 * a denial; a `401` signs out.
 */
export async function uploadFile(slug: string, field: string, file: File): Promise<UploadReceipt> {
  const form = new FormData()
  form.append('resource', slug)
  form.append('field', field)
  form.append('file', file, file.name)
  const token = xsrfToken()
  const response = await fetch(`${bootstrap.apiBase}/uploads`, { method: 'POST', headers: { Accept: 'application/json', ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}) }, credentials: 'same-origin', body: form })
  const payload = parseJson(await response.text())
  followIdentity(response.status, payload)
  announceReadOnly(response.status, payload)
  if (response.status === 401) {
    deny(401)
    endSession()
  }
  if (!response.ok) throw new ApiError(response.status, tokenMismatch(response) || moved(response.status, payload) ? pageExpired() : (payload.error ?? { code: 'http_error', message: response.statusText }), payload)
  return payload as UploadReceipt
}

const SCHEMA_KEY = panelKey('schema')

interface SchemaPrefetch {
  etag: string | null
  apiBase?: string
  identity?: string | null
  invalidated?: boolean
  /** The tab's stored schema carries the bootstrap's `schema_etag`: nothing was fetched. */
  warm?: boolean
  promise: Promise<Response> | null
  close?: () => void
}

/**
 * The `ETag` `GET /schema` answered this page's identity with when the shell was built. Only the
 * first load may trust it: any later one (a revocation's revalidation) asks the server.
 */
let bootSchemaTag: string | null = typeof bootstrap.schema_etag === 'string' ? bootstrap.schema_etag : null

/**
 * The opaque part of a valid entity tag (`"…"` or `W/"…"`), or `null` for anything else. A
 * compressing proxy weakens the manifest's tag on its way to the browser while the shell names it
 * strong: both forms are the same manifest. A missing or malformed tag never matches anything.
 */
function opaqueTag(tag: unknown): string | null {
  if (typeof tag !== 'string') return null
  const match = /^(?:W\/)?("[\x21\x23-\x7e\x80-\xff]*")$/.exec(tag)
  return match ? match[1] : null
}

/**
 * Whether a `304`'s `ETag` vouches for the copy held under `held`: both valid and the same tag in
 * either form. A `304` naming another tag, or none, may come from an intermediary that added a
 * validator for the current reply while the held one is older, so it never reuses the copy.
 */
export function sameTag(reply: string | null, held: string | null | undefined): boolean {
  const tag = opaqueTag(reply)
  return tag !== null && tag === opaqueTag(held)
}

/**
 * The tab's stored `/schema`, when it has the shape this app stores: an envelope with its ETag and a
 * manifest with an actor and resources. Anything else (another build's copy, a truncated or edited
 * one) is dropped, and the manifest is fetched without it.
 */
function storedSchema(): { etag: string; identity?: string | null; manifest: Manifest } | null {
  let raw: unknown = null
  try {
    raw = parseExact(sessionStorage.getItem(SCHEMA_KEY) ?? 'null')
  } catch {
    raw = undefined
  }
  if (raw === null) return null
  const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
  const envelope = isObject(raw) ? raw : null
  const manifest = envelope && isObject(envelope.manifest) ? envelope.manifest : null
  const valid =
    envelope !== null &&
    opaqueTag(envelope.etag) !== null &&
    (envelope.identity === undefined || envelope.identity === null || typeof envelope.identity === 'string') &&
    manifest !== null &&
    isObject(manifest.actor) &&
    typeof manifest.actor.id === 'string' &&
    Array.isArray(manifest.resources) &&
    manifest.resources.every((resource) => isObject(resource) && typeof resource.slug === 'string')
  if (!valid) {
    forgetSchema()
    return null
  }
  return envelope as unknown as { etag: string; identity?: string | null; manifest: Manifest }
}

function isExpiredImpersonation(manifest: Manifest): boolean {
  const expiresAt = manifest.actor?.impersonation?.expires_at
  if (!expiresAt) return false
  const parsed = Date.parse(expiresAt)
  return Number.isFinite(parsed) && parsed <= Date.now()
}

/**
 * Loads `/schema`, revalidating a cached copy with its ETag (`304` reuses it). Its app text is
 * translated (`translateManifest`) unless `english`: the first load runs beside the catalog's
 * fetch, so `main.tsx` translates it once the catalog has settled.
 */
export async function loadManifest({ english = false }: { english?: boolean } = {}): Promise<Manifest> {
  const cached = storedSchema()
  const win = window as unknown as { __backroomSchemaPrefetch?: SchemaPrefetch }
  const prefetched = win.__backroomSchemaPrefetch
  delete win.__backroomSchemaPrefetch
  prefetched?.close?.()
  const expectedEtag = cached && typeof cached.etag === 'string' ? cached.etag : null
  const expectedIdentity = bootstrap.identity || null
  const bootTag = bootSchemaTag
  bootSchemaTag = null
  // The stored schema is the one the server would send now (the shell said so with its ETag, for
  // this identity): use it without a request. Either form of the tag will do, as the proxy may have
  // weakened it. Not after another tab changed the identity, nor for a view whose time ran out
  // (the server ends it on its next request).
  if (
    cached &&
    opaqueTag(bootTag) !== null &&
    opaqueTag(cached.etag) === opaqueTag(bootTag) &&
    (cached.identity ?? null) === expectedIdentity &&
    !prefetched?.invalidated &&
    !isExpiredImpersonation(cached.manifest)
  ) {
    setRevision(cached.etag)
    const manifest = dependOn(cached.manifest)
    return english ? manifest : translateManifest(manifest)
  }
  // The identity too, so a screen of a view that ended learns its way back.
  const headers: Record<string, string> = { Accept: 'application/json', ...identityHeaders() }
  if (expectedEtag) headers['If-None-Match'] = expectedEtag
  // Past the browser's HTTP cache (`no-store`): the tab validates its copy itself, and a cached
  // body would come back as a 200 for a validator the app never saw, after an intermediary's 304.
  const fetchFresh = () => fetch(`${bootstrap.apiBase}/schema`, { headers, credentials: 'same-origin', cache: 'no-store' })
  const fetchUnconditional = () => {
    const plain = { ...headers }
    delete plain['If-None-Match']
    return fetch(`${bootstrap.apiBase}/schema`, { headers: plain, credentials: 'same-origin', cache: 'no-store' })
  }
  const canAdopt =
    Boolean(prefetched?.promise) &&
    !prefetched!.invalidated &&
    prefetched!.etag === expectedEtag &&
    (prefetched!.apiBase === undefined || prefetched!.apiBase === bootstrap.apiBase) &&
    (prefetched!.identity === undefined || prefetched!.identity === expectedIdentity)
  let adopted = false
  let response: Response
  if (canAdopt) {
    try {
      response = await prefetched!.promise!
      adopted = true
    } catch {
      // Transport rejection on the speculative prefetch: fall back once to a live fetch.
      response = await fetchFresh()
    }
  } else {
    response = await fetchFresh()
  }
  if (response.status === 304 && cached) {
    // A 304 vouches for the stored copy only when it names that copy's tag (`sameTag`); otherwise
    // read the manifest once, without a tag. Should that read be a 304 too, it fails below rather
    // than asking again.
    if (!sameTag(response.headers.get('etag'), cached.etag)) {
      response = await fetchUnconditional()
      adopted = false
    } else if (adopted && isExpiredImpersonation(cached.manifest)) {
      response = await fetchFresh()
      adopted = false
    } else {
      if (sessionEnded) {
        const error = new ApiError(401, { code: 'unauthenticated', message: 'Signed out.' })
        error.deniedLive = true
        throw error
      }
      setRevision(cached.etag)
      // A copy stored before it named its identity learns it now, so the next page skips the request.
      if ((cached.identity ?? null) !== expectedIdentity) {
        try {
          sessionStorage.setItem(SCHEMA_KEY, exactJson({ etag: cached.etag, identity: expectedIdentity, manifest: cached.manifest }))
        } catch {
          // Storage is a convenience; the manifest still loads.
        }
      }
      const manifest = dependOn(cached.manifest)
      return english ? manifest : translateManifest(manifest)
    }
  }
  // Exactly: an enum or default beyond 2^53 keeps its digits.
  const read = (from: Response) => from.text().then(parseExact).catch(() => ({}))
  let payload = await read(response)
  if (adopted && response.ok && isExpiredImpersonation(payload as Manifest)) {
    response = await fetchFresh()
    payload = await read(response)
  }
  // A view of this panel ended: back the way it came.
  followIdentity(response.status, payload)
  if (response.status === 401) {
    deny(401)
    endSession()
  }
  if (!response.ok) {
    const error = new ApiError(response.status, moved(response.status, payload) ? pageExpired() : (payload.error ?? { code: 'http_error', message: response.statusText }), payload)
    error.deniedLive = response.status === 401
    throw error
  }
  if (sessionEnded) {
    const error = new ApiError(401, { code: 'unauthenticated', message: 'Signed out.' })
    error.deniedLive = true
    throw error
  }
  const etag = response.headers.get('etag')
  // The authorization revision: list counts, view counts, and badges are keyed by it.
  setRevision(etag)
  // Stored as it came (the tab revalidates with the tag it was given), and only a valid one. A reply
  // without one replaces the stored copy too: the next load must not revalidate an older manifest.
  if (opaqueTag(etag) !== null) {
    try {
      sessionStorage.setItem(SCHEMA_KEY, exactJson({ etag, identity: expectedIdentity, manifest: payload }))
    } catch {
      // Storage is a convenience; the manifest still loads.
    }
  } else {
    forgetSchema()
  }
  const manifest = dependOn(payload as Manifest)
  return english ? manifest : translateManifest(manifest)
}

/** Every manifest load feeds the cache its `resources[].depends_on` (a write refreshes dependents). */
function dependOn(manifest: Manifest): Manifest {
  viewFrom = manifest.actor?.impersonation?.from?.url ?? null
  setDependencies(Object.fromEntries((manifest.resources ?? []).map((resource) => [resource.slug, resource.depends_on])))
  return manifest
}

export function query(params: Record<string, string | number | undefined | null>): string {
  const search = new URLSearchParams()
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== null && value !== '') search.set(key, String(value))
  }
  const text = search.toString()
  return text ? `?${text}` : ''
}
