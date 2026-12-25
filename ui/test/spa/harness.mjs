// The harness every SPA test module shares: the shard counter behind test(), mount(), teardown() and the wire contract check.
import { after, afterEach, test as nodeTest } from 'node:test'
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { JSDOM, VirtualConsole } from 'jsdom'
import { bundle as contract, check, checkValue, format as formatViolation } from '../contract.mjs'
import { find as findRoute, label as routeLabel } from '../../scripts/contract-routes.mjs'

/** The test sources' directory (`ui/test/`): every file a test reads resolves from it, wherever the test is declared. */
const TEST_DIR = new URL('../', import.meta.url)
export const testUrl = (path) => new URL(path, TEST_DIR)
/** The text of every test source: this entry file and the modules under `spa/`, one after the other. */
export function testSources() {
  const modules = existsSync(testUrl('spa/')) ? readdirSync(testUrl('spa/')).filter((name) => name.endsWith('.mjs')).sort() : []
  return [testUrl('spa.test.mjs'), ...modules.map((name) => testUrl(`spa/${name}`))].map((url) => readFileSync(url, 'utf8')).join('\n')
}
// The test build (`vite build --mode test`, which `npm test` runs first): the production build in
// the crate's `dist/app` has no test hooks.
const bundle = readFileSync(testUrl('../test-dist/app.js'), 'utf8')
/** The bundle runs as a strict async function body, not an imported module: the module map keeps
 * every imported module (and the window it closed over) for the life of the process, while a
 * function's code and state are collected once its window is torn down. */
const AsyncFunction = (async () => {}).constructor
const [shard, shards] = (process.env.SPA_SHARD ?? '1/1').split('/').map(Number)
let declared = 0
/** The running test's name, for the wire contract's fallback count. */
export let current = ''
/** `SPA_LIST=1` prints every declared test's name and runs none, to compare the suite's tests
 * before and after a change that moves them (`--test-name-pattern` lists only the tests it runs). */
const LIST = process.env.SPA_LIST === '1'
if (LIST) process.on('exit', () => console.log(`# spa-declared ${declared}`))
/** How long one test may run: a promise that never settles fails its test instead of hanging its shard. */
const TEST_TIMEOUT_MS = 60_000
/** `node:test`'s `test`, for this shard's tests only. */
export const test = (name, fn) => {
  if (LIST) {
    declared++
    console.log(`# spa-test ${JSON.stringify(name)}`)
    return
  }
  if (declared++ % shards === shard - 1) {
    nodeTest(name, { timeout: TEST_TIMEOUT_MS }, (...args) => {
      current = name
      return fn(...args)
    })
  }
}
// The wire contract (test/contract.mjs): every scripted reply is checked before its delay, and a
// test whose replies broke it fails at teardown. `SPA_CONTRACT=report` lists the violations per
// shard instead, for a burn-down. The fallback reply for an unscripted request can't be checked:
// it is counted, once per test and route, and `npm test` fails when any is left.
export const REPORT = process.env.SPA_CONTRACT === 'report'
if (process.env.SPA_CONTRACT && !REPORT) throw new Error(`SPA_CONTRACT is \`${process.env.SPA_CONTRACT}\`: leave it unset, or set it to \`report\``)
const fallbacks = new Set()
const reported = []
export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
export let open = null
/** Makes `w` the open window, so the next teardown closes it: for a test that builds its own. */
export function adoptWindow(w) {
  open = w
}

/**
 * Closes the open app, then fails when its scripted replies broke the wire contract (the window
 * is closed first, so the next mount starts clean). `enforce` overrides `SPA_CONTRACT=report`.
 */
export function teardown(enforce = !REPORT) {
  const errors = open?.__contractErrors ?? []
  try {
    // A closed window's bundle still runs on this process's timers and resolves `fetch` and
    // `document` to the next test's: a sign-out stops its polls and run watchers, and unmounting
    // clears its timers, first.
    try {
      open?.__backroomCache?.forgetAll()
      open?.__backroomUnmount?.()
    } catch {
      // A test that already tore its window down.
    }
  } finally {
    open?.close()
    open = null
  }
  if (!errors.length) return
  if (!enforce) {
    reported.push(...errors)
    return
  }
  throw new Error(`wire contract: ${errors.length} scripted repl${errors.length === 1 ? 'y' : 'ies'} broke the contract\n${errors.map(formatViolation).join('\n')}`)
}
afterEach(() => teardown())
after(() => {
  console.log(`# contract-fallbacks ${fallbacks.size}`)
  // For scripts/test.mjs, which sums the shards (the test runner escapes what a test prints).
  if (process.env.SPA_CONTRACT_OUT) {
    writeFileSync(process.env.SPA_CONTRACT_OUT, JSON.stringify({ fallbacks: [...fallbacks], violations: reported }))
  }
  setImmediate(() => process.exit(process.exitCode ?? 0))
})
/** The fixture manifests' record actions, each runnable (a reason would say why one isn't). */
export const RECORD_ACTIONS = { publish: null, feature: null, purge: null }
/** A record read's reply body. */
export const record = (data, extra = {}) => ({ data, labels: {}, version: 'v1', actions: RECORD_ACTIONS, ...extra })
/** A list page's reply body; `has_more` follows `total` unless given. */
export const listBody = (rows, { page = 1, per_page = 25, total = rows.length, ...extra } = {}) => ({
  data: rows, page, per_page, total, has_more: total !== null && page * per_page < total, has_more_exact: true, total_exact: total !== null, labels: {}, ...extra,
})

/** A fixed-size `ResizeObserver` (jsdom has none): every observed box is 400 × 200. */
export class FixedResizeObserver {
  constructor(callback) { this.callback = callback }
  observe(target) {
    const box = { inlineSize: 400, blockSize: 200 }
    this.callback([{ target, contentRect: { width: 400, height: 200, top: 0, left: 0, right: 400, bottom: 200, x: 0, y: 0 }, borderBoxSize: [box], contentBoxSize: [box] }], this)
  }
  unobserve() {}
  disconnect() {}
}

/** The shell's own reads, which every screen sends whatever the test is about. */
const SHELL_READS = new Set(['/inbox', '/badges', '/approvals/waiting', '/banner', '/notifications'])

/**
 * Whether a request is one of the shell's own reads or a list's count, which a test's catch-all
 * answers with `incidental()` rather than with the reply it was written for.
 */
export function shellRead(method, path) {
  if (method !== 'GET') return false
  const route = path.split('?')[0]
  return SHELL_READS.has(route) || isCount(route)
}

/** Whether `path` is a list's count. */
export const isCount = (path) => /^\/resources\/[^/]+\/count$/.test(path.split('?')[0])
/** A list's count reply: `total`, exact unless it is `null`. */
export const countOf = (total, exact = total !== null) => ({ body: { total, exact } })

export function incidental(method, path) {
  const route = method === 'GET' ? path.split('?')[0] : null
  if (route === '/inbox') return { body: inbox() }
  if (route === '/badges') return { body: { data: {}, pages: {} } }
  if (route === '/approvals/waiting') return { body: { count: 0 } }
  if (route === '/banner') return { body: { banner: null } }
  if (route === '/notifications') return { body: { data: [], has_more: false, actors: NO_ACTORS } }
  if (route === '/tokens' || route === '/approvals') return { body: named([]) }
  if (route === '/runs') return { body: runsPage([]) }
  if (route === '/audit') return { body: auditPage([]) }
  if (route === '/governance') return { body: governance() }
  if (route && /^\/approvals\/[^/]+$/.test(route)) return { body: named(approvalView({ id: decodeURIComponent(route.split('/')[2]) })) }
  if (route && /^\/runs\/[^/]+$/.test(route)) return { body: named(runView(decodeURIComponent(route.split('/')[2]))) }
  if (route && isCount(route)) return countOf(0)
  if (route && /^\/resources\/[^/]+$/.test(route)) return { body: listBody([]) }
  // A record read: the record with that key and nothing else.
  const key = route?.match(/^\/resources\/[^/]+\/records\/([^/]+)$/)?.[1]
  if (key) return { body: record({ id: /^\d+$/.test(key) ? Number(key) : decodeURIComponent(key) }) }
  return { body: { data: [] } }
}

/**
 * Mounts the SPA at `path`. `api(method, path, body)` returns `{ status?, statusText?, headers?, body, delay? }`.
 * `settle` is how long to wait after mounting (timing tests pass 0).
 */
/**
 * The bootstrap `spa.rs` writes for a panel without options: English only, no sign-out, logo,
 * accent or environment, and no session or identity. A test's `bootstrap` overrides it key by key.
 */
const BOOTSTRAP = {
  panel: 'main',
  apiBase: '/admin/api/v2',
  assetsBase: '/vendor/backroom',
  webPath: '/admin',
  brand: 'Test',
  logoutUrl: null,
  logo: null,
  accent: null,
  environment: null,
  session_key: null,
  identity: null,
  schema_etag: null,
  locale: 'en',
  locales: [{ locale: 'en', name: 'English' }],
  catalogUrl: null,
  loadingLabel: 'Loading Test…',
}

/**
 * `before(window)` runs before the window's `fetch` and globals exist; `shell(window, { channels })`
 * runs after them, just before the bundle, as the shell's own inline scripts do.
 */
export async function mount(path, schema, api, { bootstrap = {}, before, shell: beforeBundle, settle = 250 } = {}) {
  // jsdom's own errors are printed, except that it can't follow a full-page navigation (sign-out).
  const virtualConsole = new VirtualConsole().sendTo(console, { omitJSDOMErrors: true })
  virtualConsole.on('jsdomError', (error) => !error.message.startsWith('Not implemented: navigation') && console.error(error.stack, error.detail))
  teardown()
  const dom = new JSDOM('<!doctype html><html><body><div id="root"></div></body></html>', { url: `http://localhost/admin${path}`, pretendToBeVisual: true, virtualConsole })
  open = dom.window
  dom.window.ResizeObserver = FixedResizeObserver
  const calls = []
  const signals = []
  const raws = []
  const preconditions = []
  // `METHOD path` of each request sent with `keepalive` (it outlives a full-page navigation).
  const keepalives = []
  // Each request's headers, and this window's `BroadcastChannel`s and what they posted.
  const headers = []
  const channels = []
  const posted = []
  dom.window.BroadcastChannel = class extends dom.window.EventTarget {
    constructor(name) {
      super()
      this.name = name
      channels.push(this)
    }
    postMessage(data) { posted.push(data) }
    close() {}
  }
  // The shell's bootstrap element, as `spa.rs` writes it: JSON data with `<` escaped.
  const data = dom.window.document.createElement('script')
  data.type = 'application/json'
  data.id = 'backroom-bootstrap'
  const shell = { ...BOOTSTRAP, ...bootstrap }
  data.textContent = JSON.stringify(shell).replace(/</g, '\\u003c')
  dom.window.__contractErrors = []
  const brokenShell = checkValue('Bootstrap', shell)
  if (brokenShell) dom.window.__contractErrors.push({ request: 'the bootstrap', route: null, status: '-', ...brokenShell })
  dom.window.document.head.append(data)
  // Awaited: a loader may import eager extension modules into the window before the bundle boots.
  await before?.(dom.window)
  // `settle` counts from the manifest's reply, so a busy machine's slow bundle start never eats it.
  let schemaServed
  const served = new Promise((resolve) => { schemaServed = resolve })
  dom.window.fetch = async (url, init = {}) => {
    const method = init.method ?? 'GET'
    const relative = url.replace('/admin/api/v2', '')
    // An upload sends multipart `FormData`, which stays as it is.
    const body = init.body === undefined ? undefined : typeof init.body === 'string' ? JSON.parse(init.body) : init.body
    calls.push({ method, path: relative, body })
    headers.push({ method, path: relative, headers: { ...(init.headers ?? {}) } })
    signals.push({ path: relative, signal: init.signal, redirect: init.redirect, cache: init.cache })
    if (method !== 'GET') preconditions.push(init.headers?.['If-Match'] ?? null)
    if (init.body !== undefined) raws.push(init.body)
    if (init.keepalive) keepalives.push(`${method} ${relative}`)
    // A record page reads its pending requests from the record itself (`?with=pending`).
    // Tests answer the plain record path, and its requests through `/approvals?…record=`, as before.
    const record = /^(\/resources\/[^/?]+\/records\/[^/?]+)\?with=pending$/.exec(relative)
    const asked = record ? record[1] : relative
    // A schema function may answer a whole reply (`{ __reply: { status, body } }`).
    const schemaBody = relative === '/schema' ? (typeof schema === 'function' ? schema(init.headers ?? {}) : schema) : undefined
    // An API that never reads the path (fewer than two parameters) answers every request alike, so
    // it isn't scripting the shell's own reads or a list's count: those get `incidental()`.
    const blind = typeof api === 'function' && api.length < 2 && shellRead(method, relative)
    const scripted = relative === '/schema' ? schemaBody?.__reply ?? { body: schemaBody } : blind ? incidental(method, relative) : api(method, asked, body)
    let reply = scripted ?? { body: { data: {} } }
    if (record && reply.body && typeof reply.body === 'object' && !reply.body.pending && (reply.status ?? 200) < 300) {
      const [, slug, id] = /^\/resources\/([^/]+)\/records\/(.+)$/.exec(record[1])
      const pending = api('GET', `/approvals?status=pending&resource=${slug}&record=${id}&limit=50`, undefined)
      // An API that answers every path with a list page names no requests: only approvals count. An
      // approval is known by its action, so one that lacks a key the server writes is merged in and
      // fails the record's check rather than vanishing.
      const approvals = Array.isArray(pending?.body?.data) ? pending.body.data.filter((item) => typeof item?.action_name === 'string' && typeof item?.idempotency_key === 'string') : []
      reply = { ...reply, body: { ...reply.body, pending: { data: approvals, actors: pending?.body?.actors ?? NO_ACTORS } } }
    }
    // An answer that comes in parts, which `answering()` plays and checks.
    if (reply.stream) {
      return new Response(reply.stream(init.signal), { status: 200, headers: { 'content-type': 'text/event-stream' } })
    }
    const text = typeof reply.body === 'string' ? reply.body : JSON.stringify(reply.body)
    const status = reply.status ?? 200
    // Header names are case-blind: a scripted `Content-Type` replaces the default, as on the wire.
    const replyHeaders = new Headers(reply.headers ?? {})
    if (!replyHeaders.has('content-type')) replyHeaders.set('content-type', 'application/json')
    const contentType = replyHeaders.get('content-type')
    // Checked before the delay, so a reply still pending when the test ends is checked too.
    if (!scripted) {
      const found = findRoute(contract, method, relative, 'session')
      fallbacks.add(`${current} :: ${found.entry ? routeLabel(found.entry) : `${method} ${relative}`}`)
    } else if (!reply.__unchecked) {
      // A `204` or `304` goes out without a body, so a scripted `null` is no body either.
      const sent = (status === 204 || status === 304) && reply.body == null ? undefined : text
      const broken = check({ apiBase: shell.apiBase, method, url, status, contentType, text: sent })
      if (broken) dom.window.__contractErrors.push({ test: current, request: `${method} ${relative}`, status, ...broken })
    }
    if (reply.delay) await sleep(reply.delay)
    if (relative === '/schema') schemaServed()
    // A reply may script its reason phrase (`statusText`); HTTP/2 sends none, so none is the default.
    return new Response(status === 204 || status === 304 ? null : text, { status, statusText: reply.statusText ?? '', headers: replyHeaders })
  }
  for (const key of ['window', 'document', 'navigator', 'location', 'history', 'sessionStorage', 'localStorage', 'fetch', 'Event', 'CustomEvent', 'KeyboardEvent', 'MouseEvent', 'FocusEvent', 'PopStateEvent', 'HTMLElement', 'SVGElement', 'Node', 'getComputedStyle', 'requestAnimationFrame', 'cancelAnimationFrame', 'ResizeObserver', 'MutationObserver', 'BroadcastChannel']) {
    Object.defineProperty(globalThis, key, { value: dom.window[key], configurable: true, writable: true })
  }
  await beforeBundle?.(dom.window, { channels })
  await new AsyncFunction(`'use strict';\n${bundle}`)()
  if (settle > 0) await Promise.race([served, sleep(2000)])
  await sleep(settle)
  const $ = (selector) => dom.window.document.querySelector(selector)
  const $$ = (selector) => [...dom.window.document.querySelectorAll(selector)]
  const fieldInput = (name) => $$('form label, form [role=group][aria-labelledby]').find((label) => label.querySelector('span')?.textContent.startsWith(name))?.querySelector('input, textarea, select')
  const type = async (input, text) => {
    const proto = input.tagName === 'TEXTAREA' ? dom.window.HTMLTextAreaElement.prototype : dom.window.HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(input, text)
    input.dispatchEvent(new dom.window.Event('input', { bubbles: true }))
    await sleep(30)
  }
  const click = async (element) => {
    element.click()
    await sleep(250)
  }
  const button = (text) => $$('button').find((candidate) => candidate.textContent.trim() === text)
  const submit = async () => {
    $('form').dispatchEvent(new dom.window.Event('submit', { bubbles: true, cancelable: true }))
    await sleep(100)
  }
  return { dom, calls, signals, $, $$, fieldInput, type, click, button, submit, writes: () => calls.filter((call) => call.method !== 'GET'), raws, preconditions, keepalives, headers, channels, posted }
}

// An approval as the server answers it: the stored approval's fields and the viewer's view of it.
/**
 * A `text/event-stream` answer a test plays event by event: `reply` is what the scripted API
 * returns, `send(...events)` adds events (each checked against the contract), `text(raw)` adds bytes
 * as they are, `end()` closes it, and `left()` says whether the browser closed it.
 */
export function answering() {
  const encoder = new TextEncoder()
  let out
  let left = false
  const body = new ReadableStream({ start: (controller) => { out = controller } })
  const text = async (raw) => {
    out.enqueue(typeof raw === 'string' ? encoder.encode(raw) : raw)
    await sleep(40)
  }
  return {
    reply: {
      stream: (signal) => {
        signal?.addEventListener('abort', () => {
          left = true
          out.error(signal.reason)
        })
        return body
      },
    },
    text,
    send: async (...events) => {
      for (const event of events) {
        const broken = checkValue('AssistantEvent', event)
        if (broken) throw new Error(`not an event of the contract: ${JSON.stringify(broken)}`)
      }
      await text(events.map((event) => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join(''))
    },
    end: async () => {
      out.close()
      await sleep(60)
    },
    left: () => left,
  }
}

/** The reply to `GET /approvals…` when `rows` are the requests: one of them by its path, else the list. */
export const requestsReply = (path, rows, actors = NO_ACTORS) => {
  if (!path.startsWith('/approvals') || shellRead('GET', path)) return incidental('GET', path)
  const one = rows.find((row) => path === `/approvals/${row.id}`)
  return { body: one ? { data: one, actors } : { ...named(rows), actors } }
}

export const approvalView = (extra = {}) => ({
  id: 'a1', idempotency_key: 'key-1', resource_slug: 'articles', action_name: 'publish', side_effect: 'mutating', target_ids: ['1'], input: {},
  diff_preview: null, approver_roles: ['admin'], status: 'pending', requested_by_id: 'agent:9', requested_by_kind: 'agent', requested_roles: ['editor'],
  requested_token_id: null, approved_by_id: null, decision_reason: null, result: null, expires_at: '2099-01-01T00:00:00Z', decided_at: null,
  created_at: '2026-01-01T00:00:00Z', run_id: null, surface: null, trace_id: null, on_behalf_of: null, confirm_by_id: null,
  provenance: { surface: null, trace_id: null, token_name: null }, decided_by_id: null, decision_kind: null, decision: { can_decide: true, reason: null },
  target_count: 1, target_ids_truncated: false, target_query: null, target_query_hidden: false, result_withheld: false, run: null,
  matched_count: null, skips: [], rejected: [], request_reason: null, can_withdraw: false, action_label: 'Publish', action_description: null,
  changed_since: null, ...extra,
})
// The approvals list, a request, a run: each read carries its actors' names.
export const named = (data, actors = NO_ACTORS) => ({ data, actors })
// `GET /governance`: every tile's number, `null` where the viewer may not see it.
export const governance = (extra = {}) => ({
  data: { waiting: null, agent_actions: null, agent_outcomes: ['ok', 'error', 'pending_approval', 'expired'], refused: null, active_tokens: null, window: { from: '2026-03-01T10:00:00Z', to: '2026-03-02T10:00:00Z' }, ...extra },
})

export const page = (data, more = false) => ({ body: { data, page: 1, per_page: 25, total: null, total_exact: false, has_more: more, has_more_exact: true, labels: {} } })
export const auditPage = (rows, { page = 1, total = rows.length } = {}) => ({ data: rows, page, per_page: 50, total, actors: NO_ACTORS })

// ── Runs, results and notifications ──────────────────────────────────────────────────────────────

export function runView(id, extra = {}) {
  return {
    id, resource: 'articles', action: 'publish', action_label: 'Publish', status: 'running',
    progress: { total: 40, done: 12, failed: 0, skipped: 0 }, waiting_for_worker: false,
    requested_by: 'user:1', requested_by_kind: 'human', approval_id: null, approved_by: null,
    target_count: 40, matched_count: null, target_ids: [], target_ids_truncated: false, target_query: null, target_query_hidden: false,
    outcomes: null, outcomes_truncated: false, skips: [], error: null, note: null, result: null, result_withheld: false,
    notification_id: null, queued_at: new Date(Date.now() - 60_000).toISOString(), started_at: new Date(Date.now() - 50_000).toISOString(),
    finished_at: null, cancel_requested_at: null, can_cancel: true, ...extra,
  }
}
export function runsPage(rows, extra = {}) { return { data: rows, page: 1, per_page: 20, has_more: false, actors: { human: { 'user:1': 'Ada Admin' }, agent: {}, service: {} }, ...extra } }
export function inbox(extra = {}) { return { approvals_waiting: 0, notifications_unread: 0, runs_active: 0, has_approvals: false, ...extra } }
/** A notices page's `actors` when no bot sent any of them. */
export const NO_ACTORS = { human: {}, agent: {}, service: {} }
