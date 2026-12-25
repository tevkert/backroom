// Builders and helpers that more than one SPA test module uses.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { check } from '../contract.mjs'
import { approvalView, auditPage, countOf, incidental, isCount, listBody, mount, page, record, shellRead, sleep, testUrl } from './harness.mjs'

// A list's row request (not its deferred `/count` or `/views`), without the `fields=` and
// `count=false` the index adds to every row request.
export const isRows = (path, slug = 'articles') => new RegExp(`^/resources/${slug}(\\?|$)`).test(path)
export const bare = (path) => path.replace(/[?&]fields=[^&]*/, '').replace(/[?&]count=false/, '').replace(/^([^?]*)&/, '$1?')

// Replies as the server sends them, every field there (the optional ones only when given).
/** A create's or update's reply: the written record, its version and its links. */
export const written = (data, extra = {}) => ({ data, version: 'v1', links: {}, ...extra })
// An action that ran: the server sends every key but `artifact` and `reveal`.
export const completed = (extra = {}) => ({ status: 'completed', result: null, message: null, tone: 'positive', visit: null, download: null, open: null, view: null, ...extra })
// A request that waits for an approval (`202`).
export const awaiting = (approval_id, extra = {}) => ({ status: 'pending_approval', approval_id, expires_at: '2099-01-01T00:00:00Z', confirm_by: null, approver_roles: ['admin'], ...extra })

/** A create form's API: its `POST` answers `201` with the written record, and every read the record. */
export const createdAs = (body) => (method) => (method === 'POST' ? { status: 201, body: written(body.data) } : { body: record(body.data) })

/** The kind the server publishes for a field of `schema`, when a test doesn't name one. */
function kindOf(schema, hints) {
  if (hints.relation) return 'relation'
  if (hints.relation_kind === 'many') return 'many'
  if (hints.file) return 'file'
  if (hints.raw_json) return 'raw_json'
  if (schema.enum) return 'enum'
  const type = [schema.type].flat().find((name) => name !== 'null')
  if (type === 'integer') return 'integer'
  if (type === 'number') return 'float'
  if (type === 'boolean') return 'bool'
  if (type === 'object') return 'raw_json'
  return { 'date-time': 'timestamp', date: 'date', time: 'time', uuid: 'uuid' }[schema.format] ?? 'string'
}

/**
 * A field as the manifest publishes it: its JSON Schema and `x-admin` hints. Writable on create and
 * update when it is writable, optional, and of the kind its schema implies, unless `hints` says
 * otherwise.
 */
export const field = (name, schema, hints = {}) => {
  const writable = hints.writable ?? true
  return {
    title: name,
    ...schema,
    'x-admin': { name, kind: kindOf(schema, hints), required: false, writable, writable_on_create: writable, writable_on_update: writable, ...hints },
  }
}

/** What a store supports: everything a database table does. */
const CAPABILITIES = { read_only: false, create: true, update: true, delete: true, sortable: true, filterable: true, searchable: true, paginate: true, count: true, aggregate: true, list_keys: true }

/** The server's places for an action, by target, when the action names none. */
const PLACEMENTS = { records: ['bulk', 'row', 'detail'], single: ['row', 'detail'], standalone: ['index'] }

/**
 * An action's manifest entry: a mutating action on selected records, offered wherever its target
 * allows, that runs during the request with no approval, confirmation, preview or secret.
 */
export const actionEntry = (extra = {}) => {
  const target = extra.target ?? 'records'
  return {
    name: 'publish', label: 'Publish', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target,
    placement: PLACEMENTS[target], confirm_text: null, confirm_button: null, primary: false, builtin: false, approval: null,
    confirmation: false, queued: null, preview: false, max_targets: 100, reveals: false, prefill: false, freshness: 'optional',
    on_refusal: 'fail_all', instant: false, sheet: false, hide_when_refused: false, icon: null, ...extra,
  }
}

/** A has-many list of the record page, with the columns of the child's list. */
export const relatedList = (extra = {}) => ({ kind: 'has_many', columns: null, ...extra })

/**
 * A resource as the manifest lists it: the articles, with every store capability, which the
 * actor may use (`abilities` follow the capabilities unless the test names them), and no
 * fields, actions, widgets, filters or views of their own.
 */
export const resourceEntry = ({ capabilities = {}, abilities, ...extra } = {}) => {
  const can = { ...CAPABILITIES, ...capabilities }
  return {
    default_sort: null, per_page_options: [25, 50, 100], group: null, in_navigation: true, global_search: false, preview_changes: true, subtitle_field: null,
    abilities: { get: true, create: can.create, update: can.update, delete: can.delete, soft_delete: false, duplicate: false, ...abilities },
    related: [], depends_on: [], metrics: [],
    slug: 'articles', label: 'Article', plural_label: 'Articles', id_field: 'id', icon: null, title_field: null, capabilities: can,
    fields: [], actions: [], layout: { tabs: [], panels: [], wide: false }, record_widgets: [], record_links: [], list_widgets: [],
    list_columns: null, quick_filters: [], totals: { mode: 'exact', cap: null }, export_limit: null, scope_dynamic: false, filters: [], views: [], badge: null, home: '', list_query: null, row_buttons: [], row_button_look: 'text',
    ...extra,
  }
}

/** The panel's request limits. */
const LIMITS = { max_targets: 100, max_per_page: 100, search_max_limit: 20, per_resource: ['totals.cap', 'export_limit'] }

/**
 * A manifest with one resource (the articles, with `fields`), no widgets, an empty dashboard, no
 * links or pages, and no tenancy. Its `identity` is empty, so the SPA doesn't compare it with the
 * bootstrap's, as with a test that sets neither.
 */
export function manifest({ fields, idField = 'id', capabilities = {}, actor = {}, panel = {} }) {
  const who = { id: 'user:1', kind: 'human', roles: ['admin'], read_only: false, is_admin: true, can_manage_tokens: true, bot_roles: [], ...actor }
  return {
    panel: { id: 'main', name: 'test', brand: 'Test', allow_self_approval: false, limits: LIMITS, timezone: 'UTC', menu_order: [], has_approvals: true, has_banner: false, group_keys: {}, ...panel },
    actor: {
      display_name: who.id, access_mode: 'full', on_behalf_of: null, can_read_audit: who.is_admin && who.kind === 'human', personal_tokens: null,
      oauth: false, has_oauth_tokens: false, token: null, can_impersonate: false, impersonated_by: null, impersonation: null, ...who,
    },
    identity: '',
    tenancy: null,
    resources: [resourceEntry({ id_field: idField, capabilities, fields })],
    widgets: [],
    dashboard: { columns: 4, flow: 'dense', poll: null, filters: [], items: [] },
    nav: [],
    pages: [],
  }
}

/**
 * `api` with a list's count of `total`, for a list test whose API answers every other request
 * alike.
 */
export const withCount = (api, total, exact = total !== null) => (method, path, body) =>
  isCount(path) ? countOf(total, exact) : shellRead(method, path) ? incidental(method, path) : api(method, path, body)

/**
 * What a test's catch-all answers: a valid empty reply for one of the shell's own reads or a
 * list's count, and `{ data: [] }` for anything else.
 */
/** `api` behind the shell's own reads and a list's count, which `incidental()` answers. */
export const shellFirst = (api) => (method, path, body) => (shellRead(method, path) ? incidental(method, path) : api(method, path, body))
// A token as listed: never its secret.
export const tokenRecord = (extra = {}) => ({
  id: 't1', name: 'bot', actor_id: 'agent:bot', actor_kind: 'agent', roles: ['editor'], read_only: false, access_mode: 'full', on_behalf_of: null,
  token_prefix: 'bkrm_ab', expires_at: null, last_used_at: null, revoked_at: null, created_by_id: 'user:1', created_at: '2026-01-01T00:00:00Z',
  claims: {}, claims_invalid: false, mode_invalid: false, oauth_client_id: null, oauth_client_name: null, oauth_resource: null, tripped: null, can_clear_trip: false, managed: false, ...extra,
})

export const listPage = (rows, page = 1, total = rows.length) => ({ body: listBody(rows, { page, total }) })
export const articleSchema = () =>
  manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('title', { type: 'string' }, { searchable: true, show_in_list: true, required: true }),
    ],
  })

const m8Fields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
  field('title', { type: 'string' }, { searchable: true, show_in_list: true, kind: 'string', filterable: true, sortable: true }),
  field('status', { type: 'string', enum: ['draft', 'published'] }, { show_in_list: true, filterable: true, kind: 'enum' }),
  field('published_at', { type: ['string', 'null'], format: 'date-time' }, { filterable: true, kind: 'timestamp' }),
  field('author_id', { type: ['integer', 'string', 'null'] }, { show_in_list: true, kind: 'relation', relation: { target_resource: 'articles', display_field: 'title' } }),
]
export const m8Manifest = (extra = {}) => {
  const schema = manifest({ fields: m8Fields() })
  Object.assign(schema.resources[0], { title_field: 'title', per_page_options: [25, 50], ...extra, abilities: { ...schema.resources[0].abilities, create: true, update: true, delete: true, ...extra.abilities } })
  return schema
}
export const lists = (app) => app.calls.filter((call) => call.method === 'GET' && isRows(call.path)).map((call) => bare(call.path))

export const choose = async (app, select, value) => {
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, value)
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
}

export const m9Manifest =({ actor = {}, abilities = { create: true, update: true, delete: true }, actions } = {}) => {
  const schema = manifest({
    actor,
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
      field('title', { type: 'string' }, { show_in_list: true, kind: 'string', searchable: true, panel: 'Content' }),
      field('body', { type: ['string', 'null'] }, { kind: 'text', panel: 'Content' }),
      field('status', { type: 'string', enum: ['draft', 'published'] }, { show_in_list: true, kind: 'enum', filterable: true, display: { type: 'badge', tones: [['published', 'positive']] } }),
      field('meta', { type: ['object', 'null'] }, { raw_json: true, kind: 'raw_json' }),
      field('updated_at', { type: 'string', format: 'date-time' }, { writable: false, read_only: true, kind: 'timestamp' }),
    ],
  })
  Object.assign(schema.resources[0], {
    title_field: 'title',
    abilities: { ...schema.resources[0].abilities, ...abilities },
    actions: actions ?? [actionEntry({ name: 'publish', label: 'Publish', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} } })],
    related: [relatedList({ key: 'related.comments.article_id', resource: 'comments', field: 'article_id', label: 'Comments', view_all: 'filter%5Barticle_id%5D%5Beq%5D={key}' })],
  })
  schema.resources.push(resourceEntry({
    slug: 'comments', label: 'Comment', plural_label: 'Comments', id_field: 'id', title_field: 'text',
    capabilities: { create: true, update: true, delete: true, sortable: true, filterable: true, searchable: true, paginate: true },
    abilities: { create: true, update: true, delete: true },
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
      field('text', { type: 'string' }, { show_in_list: true, kind: 'string', required: true }),
      field('article_id', { type: ['integer', 'string', 'null'] }, { show_in_list: true, kind: 'relation', filterable: true, writable_on_create: true, relation: { target_resource: 'articles', display_field: 'title' } }),
    ],
    actions: [],
  }))
  return schema
}
export const article = (extra = {}) => ({ id: 1, title: 'Hello', body: 'Text', status: 'published', meta: null, updated_at: new Date(Date.now() - 3 * 60_000).toISOString(), ...extra })
export const recordReply = (data = article(), version = 'v1') => ({ body: record(data, { version }) })
export const pendingApproval = approvalView({ created_at: new Date().toISOString() })

const m10Actions = () => [
  actionEntry({ name: 'publish', label: 'Publish', description: 'Makes it visible.', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['bulk', 'row', 'detail'], confirm_text: 'Publish these articles?', confirm_button: 'Publish', primary: true, approval: null }),
  actionEntry({ name: 'feature', label: 'Feature', description: 'Pins it.', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['row', 'detail'], approval: { by: ['editor'], ttl_seconds: 3600 } }),
  actionEntry({ name: 'purge', label: 'Purge', description: 'Deletes it for good.', side_effect: 'destructive', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['bulk'], approval: null }),
  actionEntry({ name: 'import_feed', label: 'Import feed', description: 'Reads the feed.', side_effect: 'read_only', input_schema: { type: 'object', properties: {} }, target: 'standalone', placement: ['index'], approval: null }),
]
export const m10Manifest = (extra = {}) => m9Manifest({ actions: m10Actions(), ...extra })
export const rows3 = () => [article({ id: 1, title: 'First' }), article({ id: 2, title: 'Second' }), article({ id: 3, title: 'Third' })]

// Widget payloads as the server sends them: every field there, `null` when unset.
export const fmt = {
  number: (decimals = null, unit = null) => ({ type: 'number', decimals, unit }),
  percent: (decimals = null) => ({ type: 'percent', decimals }),
}
export const card = (value, extra = {}) => ({ value, format: fmt.number(0), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better', ...extra })
const compare = (label, value, change, values = null) => ({ label, value, change, values })
export const series = (key, label, values, extra = {}) => ({ key, label, values, tone: null, ...extra })
export const tableData = (columns, rows, extra = {}) => ({ kind: 'table', columns, rows, empty_text: null, ...extra })
export const entry = (label, value, extra = {}) => ({ label, value, format: null, tone: null, ...extra })

// The metrics wire format: one item envelope per metric or widget, typed data, the manifest's layout.
export const metricItem = ({ name = 'awaiting', label = 'Awaiting review', value = 3, previous = 2, change = 50, range = '30d', ranges = ['30d', '90d'], computed_at = '2026-12-03T10:00:00Z' } = {}) => ({
  id: `metric:articles:${name}`, kind: 'metric', title: label, resource: 'articles', metric: name, range, ranges, computed_at, cached: false,
  data: { kind: 'value', value, format: fmt.number(0), compare: change === null ? null : compare(`previous ${range}`, previous, change), polarity: 'higher_is_better', label: null, tone: null, spark: null },
})
export const metricSummary = (extra = {}) => ({ name: 'awaiting', label: 'Awaiting review', kind: 'value', shape: 'value', span: 1, rows: 1, poll: null, ranges: ['30d', '90d'], range: '30d', sync: false, ...extra })
export const tile = (name, title) => ({ id: `governance:${name}`, kind: 'governance', tile: name, title, span: 1, rows: 1, poll: null })
export const dashboardItem = (extra = {}) => ({ id: 'metric:articles:awaiting', kind: 'metric', resource: 'articles', metric: 'awaiting', title: 'Awaiting review', shape: 'value', span: 1, rows: 1, poll: null, ranges: ['30d', '90d'], range: '30d', filters: [], cache_secs: null, stats: null, ...extra })
export const withDashboard = (schema, items, extra = {}) => ({ ...schema, dashboard: { columns: 4, flow: 'dense', poll: null, filters: [], items, ...extra } })
export const AWAITING = '/widgets/metric%3Aarticles%3Aawaiting'

// One strip above the list: metric cards, then list widgets; synced items carry the
// list's query, unsynced ones keep their key across list changes.
export const listWidget = (id, title, sync, extra = {}) => ({ id, kind: 'widget', title, shape: 'value', span: 1, rows: 1, poll: null, ranges: [], range: null, filters: [], cache_secs: null, stats: null, sync, ...extra })
export const listWidgetItem = (id, title, value) => ({ data: { id, kind: 'widget', title, ranges: [], range: null, computed_at: '2026-12-08T10:00:00Z', data: { kind: 'value', value, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' }, resource: null, metric: null, cached: false } })

export const m11Names = { human: { 'user:1': 'Ada Admin', 'user:2': 'Bob' }, agent: { 'agent:9': 'moderator' }, service: {} }
export const m11Approval = (id, extra = {}) => ({
  ...pendingApproval,
  id,
  created_at: new Date(Date.now() - 60_000).toISOString(),
  diff_preview: { targets: [{ id: Number(id.replace(/\D/g, '')) || 1, title: `Story ${id}`, status: 'draft' }] },
  decision: { can_decide: true, reason: null },
  provenance: { surface: 'mcp', trace_id: 'abcdef1234567890', token_name: 'moderator prod' },
  ...extra,
})
export const m11Schema = () => {
  const schema = m9Manifest()
  schema.resources[0].title_field = 'title'
  return schema
}

export const auditRow = (extra = {}) => ({
  id: 'e1', trace_id: 'trace-1', surface: 'mcp', actor_id: 'agent:9', actor_kind: 'agent', token_id: 'tok-1', requested_by_id: null,
  requested_by_kind: null, approved_by_id: null, impersonator_id: null, on_behalf_of: null, access_mode: null, event: 'resource.updated', resource_slug: 'articles', record_id: '7', subject_id: '7',
  subject_title: 'Hello, backroom', action_name: null, outcome: 'ok', before: { title: 'Hello' }, after: { title: 'Hello, backroom' },
  created_at: new Date().toISOString(), ...extra,
})

// --- Lists and data -----------------------------------------------------------------------------

export function m12Manifest(extra = {}, fields) {
  const schema = manifest({
    fields: fields ?? [
      field('id', { type: 'integer' }, { writable: false, show_in_list: false }),
      field('title', { type: 'string' }, { searchable: true, show_in_list: true }),
      field('status', { type: 'string', enum: ['draft', 'in_review'], oneOf: [{ const: 'draft', title: 'Draft' }, { const: 'in_review', title: 'Awaiting review' }] }, { show_in_list: true, filterable: true }),
      field('notes', { type: 'string' }, { list_optional: true }),
    ],
  })
  schema.resources[0].title_field = 'title'
  Object.assign(schema.resources[0], { totals: { mode: 'up_to', cap: 100000 }, home: '', ...extra })
  return schema
}
export const rowsOf = (app) => app.calls.filter((call) => isRows(call.path)).map((call) => call.path)

// ── Loading, layout, and charts ──────────────────────────────────────────────────────────────

export const go = (app, label) => app.$$('nav a').find((anchor) => anchor.textContent.trim().startsWith(label)).click()
export const heading = (app) => app.$('main h1')?.textContent ?? ''
export const auditRows = (prefix, count, extra = {}) => Array.from({ length: count }, (_, index) => auditRow({ id: `${prefix}${index}`, actor_id: `user:${prefix}${index}`, actor_kind: 'human', created_at: new Date().toISOString(), ...extra }))
/** Samples `read()` every `every` ms for `ms` ms. */
export async function sample(ms, every, read) {
  const seen = []
  const start = Date.now()
  while (Date.now() - start < ms) {
    seen.push(read())
    await sleep(every)
  }
  return seen
}
export const popTo = (app, path) => {
  app.dom.window.history.pushState({ backroomIndex: 90 + Math.random() }, '', `/admin${path}`)
  app.dom.window.dispatchEvent(new app.dom.window.PopStateEvent('popstate', { state: app.dom.window.history.state }))
}
export const chartData = (extra = {}) => ({
  kind: 'chart', chart: 'line', stacked: false, horizontal: false, x: { type: 'date', bucket: 'day' },
  categories: ['2026-12-01', '2026-12-02', '2026-12-03'], format: fmt.number(0),
  series: [{ key: 'orders', label: 'Orders', values: [3, 5, 4], tone: null }], total: 12, compare: null, ...extra,
})
export const widgetItem = (id, data, extra = {}) => ({ id, kind: 'widget', title: id, resource: null, metric: null, range: null, ranges: [], computed_at: '2026-12-03T10:00:00Z', cached: false, data, ...extra })
export const widgetSlot = (id, shape, extra = {}) => ({ id, kind: 'widget', title: id, shape, span: shape === 'value' ? 1 : 2, rows: shape === 'value' ? 1 : 3, poll: null, ranges: [], range: null, filters: [], cache_secs: null, stats: null, ...extra })
export const valueCard = (value, extra = {}) => ({ kind: 'value', ...card(value, extra) })

/** Waits for the shell's `main#main` (every 2 ms, up to 200 ms). */
export async function mainReady(app) {
  for (let waited = 0; !app.$('main#main') && waited < 200; waited += 2) await sleep(2)
  assert.ok(app.$('main#main'), 'the shell committed')
}

export const peek = (app, key) => app.dom.window.__backroomPeek(key)
export const deny = (app) => app.dom.window.dispatchEvent(new app.dom.window.Event('backroom:approvals-changed'))

// ── One cache, the list and record pages, the banner, and the bulk bar ───────────────────────────

export const cacheApi = (app) => app.dom.window.__backroomCache

// --- Saves, denials, counts, the edit form, metrics, writes -----------------------------------------

export const deleteFirstRow = async (app) => {
  await app.click(app.$$('tbody button[aria-label="Open row menu"]')[0])
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Delete')))
  await app.click([...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Delete'))
}

/** laravel-rust 0.3: a CSRF token mismatch, a `403` the `X-CSRF-Error` header tells apart from a refusal. */
export const csrfMismatch = { status: 403, headers: { 'X-CSRF-Error': 'token-mismatch' }, body: { error: { code: 'forbidden', message: 'CSRF token mismatch.' } } }
export const fixture = (name) => JSON.parse(readFileSync(testUrl(`./fixtures/${name}`), 'utf8'))

export const trashSchema = () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  schema.resources[0].title_field = 'title'
  schema.resources[0].abilities = { ...schema.resources[0].abilities, create: true, update: true, delete: true, soft_delete: true }
  schema.resources[0].list_query = { trashed: { enum: ['with', 'only'] } }
  schema.resources[0].actions = [
    actionEntry({ name: '@restore', label: 'Restore', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
  ]
  return schema
}

/** The trash marker a soft `DELETE` answers when the caller may restore the record. */
export const TRASHED_AT = '2026-12-04T10:00:00.123456Z'

// Soft deletes on the shared cache

/** Adds the soft-delete built-ins (Restore, Delete permanently) and abilities to `schema`'s first resource. */
export function withTrash(schema) {
  const resource = schema.resources[0]
  resource.abilities = { create: true, update: true, delete: true, ...resource.abilities, soft_delete: true, duplicate: true }
  resource.list_query = { trashed: { enum: ['with', 'only'] } }
  resource.actions = [
    ...resource.actions,
    actionEntry({ name: '@restore', label: 'Restore', description: '', side_effect: 'mutating', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
    actionEntry({ name: '@force_delete', label: 'Delete permanently', description: '', side_effect: 'destructive', target: 'records', placement: ['bulk', 'row', 'detail'], builtin: true, input_schema: { type: 'object', properties: {} } }),
  ]
  return schema
}

// The SPA's write paths, Undo, the trash views and the action modal.

export const trashedReply = (data = article({ title: 'Gone' })) => ({ body: { data, labels: {}, version: 'v1', actions: { '@restore': null, '@force_delete': null }, trashed: true } })
export const trashFromRecord = async (app) => {
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent.includes('Move to trash')))
  ;[...app.$('[role=dialog]').querySelectorAll('button')].find((button) => button.textContent.trim() === 'Move to trash').click()
}

// Removed records, sibling recoveries, late writes.

export const missingRecord = { status: 404, body: { error: { code: 'not_found', message: 'Record not found.' } } }
export const until = async (check, limit = 1500) => {
  for (let waited = 0; !check() && waited < limit; waited += 5) await sleep(5)
}
export const notFound = { status: 404, body: { error: { code: 'not_found', message: 'Not found.' } } }
export const RUNS_ACTIVE = ['runs', '', '?status=active']

export const toastTexts = (app) => {
  // Every toast this app showed, kept after it is dismissed (toasts leave after 4.5 s).
  if (!app.toasts) {
    app.toasts = new Map()
    // A mutation can still arrive after the window closed (its document is gone): the observer
    // stops there instead of throwing into the next test.
    let observer = null
    const record = () => {
      if (!app.dom.window.document?.body) return observer?.disconnect()
      app.$$('[role=status], [role=alert]').forEach((toast) => app.toasts.set(toast, toast.textContent))
    }
    observer = new app.dom.window.MutationObserver(record)
    observer.observe(app.dom.window.document.body, { subtree: true, childList: true, characterData: true })
    record()
  }
  return [...app.toasts.values()]
}
// Waits until `check` holds and returns its value; throws when it still doesn't after `ms`, naming
// the check, so a caller that never looks at the result can't pass on a timeout.
export const waitFor = async (check, ms = 4000) => {
  for (let waited = 0; !check() && waited < ms; waited += 25) await sleep(25)
  const held = check()
  if (!held) throw new Error(`waitFor: still false after ${ms} ms: ${check}`)
  return held
}

export const withAction = (schema, action) => {
  schema.resources[0].actions.push({ description: '', input_schema: { type: 'object', properties: {} }, approval: null, ...action })
  return schema
}
export const dialogButton = (app, text) => [...(app.$('[role=dialog]')?.querySelectorAll('button') ?? [])].find((button) => button.textContent.trim() === text)
// A dry run's targets: `matched` and `runnable`, with no titles or skips.
export const dryTargets = (matched, runnable) => ({ matched, runnable, titles: [], skipped: [], query: false, max_targets: 1000 })
export const dryRun = (extra = {}) => ({
  status: 'dry_run',
  targets: { matched: 40, runnable: 37, titles: ['Blue mug'], skipped: [{ reason: 'Already off sale.', count: 3 }], query: true, max_targets: 1000 },
  approval: null, confirmation: null, queued: { timeout_seconds: 900 }, changes: null, changes_hidden: 0, ...extra,
})

// Field links (`links` sidecar) and manifest nav links.
export const linkManifest = (nav) => {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false, show_in_list: true }),
      field('number', { type: 'string' }, { show_in_list: true, link: true }),
      field('site', { type: 'string' }, { show_in_list: true, link: true }),
      field('docs', { type: 'string' }, { show_in_list: true, link: true }),
      field('note', { type: 'string' }, { show_in_list: true }),
    ],
  })
  if (nav) {
    schema.resources[0].group = 'Content'
    schema.resources.push(resourceEntry({ ...schema.resources[0], slug: 'notes', label: 'Note', plural_label: 'Notes', group: null }))
    schema.nav = nav.map((item, index) => ({ key: String(index), new_tab: item.external, ...item }))
  }
  return schema
}
export const fieldLinks = {
  number: { href: '/admin/resources/articles/records/9', external: false, spa: '/resources/articles/records/9' },
  site: { href: 'https://shop.example.com/p/7', external: true, spa: null },
  docs: { href: '/horizon', external: false, spa: null },
}
export const linkedRows = [{ id: 7, number: 'A-7', site: 'shop', docs: 'guide', note: 'plain' }, { id: 8, number: 'A-8', site: 'other', docs: 'none', note: 'plain' }]

// --- Relations, read side ------------------------------------------------------------------------
// Tests that belong to a permitted trim carry its tag: `[trim-1]` has / has_none in FilterBar,
// `[trim-2]` the latest panel's card, `[trim-3]` chips on index.

export const manyHints = (mode, extra = {}) => ({ kind: 'many', relation_kind: 'many', writable: false, read_only: true, many: { mode, max_items: 3, target: 'topics', pivot: [], detach_needs_approval_for_bots: false, ...extra } })
export const keysSchema = { type: 'array', items: { type: ['integer', 'string'] } }
const LATEST = relatedList({ key: 'latest.comments.article_id', kind: 'latest', resource: 'comments', field: 'article_id', label: 'Latest comment', columns: null, query_template: 'filter[article_id][eq]={key}&sort=-id&per_page=1' })

/** Articles with a field-mode many field (tags), a many tab (topics, with a pivot column), one- and two-hop via columns, a has-many tab and a latest panel. */
export function m16Manifest() {
  const schema = m9Manifest()
  const articles = schema.resources[0]
  articles.fields.push(
    field('tags', keysSchema, { ...manyHints('field', { target: 'tags' }), show_in_list: true, filterable: true }),
    field('topics', keysSchema, manyHints('tab', { pivot: [{ name: 'position', label: 'Position', schema: { type: 'integer' } }] })),
    field('product_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'products', display_field: 'name' } }),
    field('product_name', { type: ['string', 'null'] }, { kind: 'string', read_only: true, writable: false, show_in_list: true, via: { resource: 'products', field: 'product_id', hops: 1 } }),
    field('supplier_name', { type: ['string', 'null'] }, { kind: 'string', read_only: true, writable: false, show_in_list: true, via: { resource: 'products', field: 'product_id', hops: 2 } }),
  )
  articles.related = [
    relatedList({ key: 'related.comments.article_id', kind: 'has_many', resource: 'comments', field: 'article_id', label: 'Comments', columns: null }),
    LATEST,
    relatedList({ key: 'many.topics', kind: 'many', relation: 'topics', resource: 'topics', field: 'topics', label: 'Topics', columns: null }),
  ]
  articles.depends_on = ['comments', 'products', 'tags', 'topics']
  const simple = (slug, label, plural) => (resourceEntry({
    slug, label, plural_label: plural, id_field: 'id', title_field: 'name', depends_on: [],
    capabilities: { create: true, update: true, delete: true, sortable: true, filterable: true, searchable: true, paginate: true },
    abilities: { create: true, update: true, delete: true },
    fields: [field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }), field('name', { type: 'string' }, { show_in_list: true, kind: 'string' })],
    actions: [],
  }))
  schema.resources[1].depends_on = ['articles']
  schema.resources.push(simple('products', 'Product', 'Products'), simple('tags', 'Tag', 'Tags'), simple('topics', 'Topic', 'Topics'))
  return schema
}

export const m16Article = (extra = {}) => article({ tags: [3, 7], product_id: 5, product_name: 'Mug', supplier_name: 'Acme', ...extra })
export const m16Record = (extra = {}, reply = {}) => ({ body: record(m16Article(extra), { labels: { tags: { 3: 'rust' } }, ...reply }) })
export const topicsPage = (rows, extra = {}) => ({ body: { data: rows, page: 1, per_page: 10, total: rows.length, has_more_exact: true, total_exact: true, has_more: false, labels: {}, pivot: Object.fromEntries(rows.map((row, index) => [String(row.id), { position: index + 1 }])), relations: {}, ...extra } })

// --- Relations, write side -----------------------------------------------------------------------

const deltaSchema = (remove = true) => ({ type: 'object', title: 'tags', properties: { add: keysSchema, ...(remove ? { remove: keysSchema } : {}) }, additionalProperties: false })
/** m16Manifest with `tags` writable by the one gate, as the manifest publishes it. */
export function m16WriteManifest() {
  const schema = m16Manifest()
  const tags = schema.resources[0].fields.find((candidate) => candidate['x-admin'].name === 'tags')
  Object.assign(tags['x-admin'], { read_only: false, writable: true, writable_on_create: true, writable_on_update: true, create_schema: deltaSchema(false), update_schema: deltaSchema() })
  return schema
}
export const sidecar = (tags = {}, topics = {}) => ({
  tags: { can_edit: true, can_attach: true, can_detach: true, approval: null, selected: [3, 7], selected_truncated: false, ...tags },
  topics: { can_edit: false, can_attach: true, can_detach: true, approval: null, ...topics },
})
/** A record whose tags show 3, 7 and 9, with 9 visible but not changeable by this actor. */
export const editableRecord = (tags = {}, topics = {}) => m16Record({ tags: [3, 7, 9] }, { labels: { tags: { 3: 'rust', 7: 'go', 9: 'ops' } }, relations: sidecar(tags, topics) })
export const tagChips = (app) => app.$$('[data-field=tags] [data-chip]')
export const pick = async (app, value) => {
  const select = app.$('[data-field=tags] select')
  select.value = String(value)
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(30)
}

export const detachable = (rows) => ({ row_actions: Object.fromEntries(rows.map((row) => [String(row.id), row.id === 2 ? {} : { '@detach.topics': null }])) })

/**
 * A list reply's `row_actions` (asked with `with=row_actions`): every row offers each of `names`,
 * runnable (`null`), as the server answers for an actor every row action applies to.
 */
export const offering = (rows, names) => ({ row_actions: Object.fromEntries(rows.map((row) => [String(row.id), Object.fromEntries(names.map((name) => [name, null]))])) })

// --- Rich and reactive forms --------------------------------------------------------------------

export const keydown = async (window, element, key) => {
  element.dispatchEvent(new window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }))
  await sleep(30)
}
/** Opens the reorder handle in `item` (a fieldset, a row or a chip) and chooses `label` from its menu. */
export const moveItem = async (app, item, label) => {
  await app.click(item.querySelector('[aria-describedby=backroom-reorder-hint]'))
  await app.click(app.$$('[role=menuitem]').find((entry) => entry.textContent.trim() === label))
}
/** A field's wrapper on a form (`data-field`). */
export const group = (app, name) => app.$$('[data-field]').find((element) => element.dataset.field === name)
export const typeIn = (app, element, text) => app.type(element, text)

export const shapes = {
  labels: field('labels', { type: ['array', 'null'], items: { type: 'string', maxLength: 50 }, maxItems: 3, uniqueItems: true }, { kind: 'tags' }),
  channels: field('channels', { type: 'array', items: { type: 'string', enum: ['web', 'shop'], oneOf: [{ const: 'web', title: 'Web shop' }, { const: 'shop', title: 'Shop' }] }, maxItems: 2, uniqueItems: true }, { kind: 'multi_select' }),
  attributes: field('attributes', { type: ['object', 'null'], additionalProperties: { type: 'string' } }, { kind: 'key_value' }),
  seo: field('seo', { type: ['object', 'null'], properties: { title: { type: ['string', 'null'], title: 'Title', description: 'Shown in search results.' }, keywords: { type: 'array', items: { type: 'string' } } }, required: ['title'], additionalProperties: false }, { kind: 'struct' }),
  variants: field('variants', { type: ['array', 'null'], items: { type: 'object', properties: { sku: { type: 'string', title: 'SKU' }, color: { type: ['string', 'null'] } }, required: ['sku'], additionalProperties: false }, maxItems: 3 }, { kind: 'repeater' }),
}

export const markdownCases = () => {
  const { cases, limits } = fixture('markdown.json')
  return [...cases, ...limits.map((limit) => ({ name: limit.name, source: limit.source ?? limit.repeat.repeat(limit.times), plain: true }))]
}
const LOADS = 'img, script, iframe, object, embed, video, audio, source, link, style, base, form'
/** Nothing that loads or runs anything, and only allowlisted hrefs. */
function assertInert(root, name) {
  assert.equal(root.querySelectorAll(LOADS).length, 0, `${name}: no loading element`)
  for (const element of root.querySelectorAll('*')) {
    for (const attribute of element.attributes) assert.ok(!/^(src|srcset|style|on)/i.test(attribute.name), `${name}: ${attribute.name}`)
  }
  for (const link of root.querySelectorAll('[href]')) assert.match(link.getAttribute('href'), /^(https?|mailto):/i, name)
}
export function assertRendered(root, entry, index) {
  const name = `${index} ${entry.name}`
  assert.ok(root, name)
  if (entry.plain) {
    assert.ok(root.querySelector('.md') === null, `${name}: falls back to plain text`)
    assert.ok(root.textContent.includes(entry.source.slice(0, 40)), name)
  } else {
    assert.equal(root.querySelector('.md')?.innerHTML, entry.html, name)
  }
  assertInert(root, name)
}
export const markdownFields = (cases) => [field('id', { type: 'integer' }, { writable: false }), ...cases.map((_, index) => field(`md${index}`, { type: ['string', 'null'] }, { kind: 'text', display: { type: 'markdown' } }))]
export const markdownRecord = (cases) => Object.fromEntries([['id', 1], ...cases.map((entry, index) => [`md${index}`, entry.source])])

export const tabbed = () => {
  const schema = manifest({ fields: [
    field('id', { type: 'integer' }, { writable: false }),
    field('name', { type: 'string' }, { tab: 'main', panel: 'Basics' }),
    field('gift', { type: 'boolean' }, { tab: 'main', panel: 'Basics' }),
    field('gift_message', { type: ['string', 'null'] }, { tab: 'main', panel: 'Basics', visible_when: { op: 'eq', col: 'gift', val: true } }),
    { ...shapes.variants, 'x-admin': { ...shapes.variants['x-admin'], tab: 'more' } },
    field('cost', { type: 'integer' }, { tab: 'main', panel: 'Internal' }),
    field('active', { type: 'boolean' }, { panel: 'Status', span: 'full' }),
  ] })
  schema.resources[0].layout = {
    tabs: [{ key: 'main', label: 'Main' }, { key: 'more', label: 'More' }],
    panels: [
      { name: 'Basics', tab: 'main', columns: 3, aside: false, collapsed: false, description: null },
      { name: 'Internal', tab: 'main', columns: 2, aside: false, collapsed: true, description: 'Not shown to customers.' },
      { name: 'Status', tab: null, columns: 1, aside: true, collapsed: false, description: null },
    ],
    wide: true,
  }
  return schema
}

// --- Rich form regressions -----------------------------------------------------------------------

export const rejected = (fields, paths, data) => (method, path) =>
  method === 'PATCH'
    ? { status: 422, body: { error: { code: 'validation_failed', message: 'The given data was invalid.', fields, paths } } }
    : path.startsWith('/resources/articles/records/1') ? { body: record(data) } : incidental(method, path)

// ── Record links ────────────────────────────────────────────────────────────────────────────────

const m17Links = () => [
  { name: 'shop', label: 'View in shop', placement: ['row', 'detail'], primary: true },
  { name: 'orders', label: 'Customer orders', placement: ['row', 'detail'], primary: false },
  { name: 'audit_trail', label: 'Audit trail', placement: ['detail'], primary: false },
]
export const m17LinkSchema = () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { searchable: true })] })
  schema.resources[0].record_links = m17Links()
  return schema
}
export const m17Shop = { href: 'https://shop.example/a', external: true, spa: null }
export const m17Orders = { href: '/admin/resources/orders?customer=1', external: false, spa: '/resources/orders?customer=1' }

// ── Files ───────────────────────────────────────────────────────────────────────────────────────

export const m17FileHints = { kind: 'file', show_in_list: true, file: { image: true, accept: ['image/png'], extensions: ['png'], max_size: 1000, public: false } }
export const m17FileSchema = () => manifest({ fields: [
  field('id', { type: 'integer' }, { writable: false }),
  field('title', { type: 'string' }, { searchable: true }),
  field('image', { type: ['object', 'null'] }, m17FileHints),
] })
export const m17Image = { name: 'mug.png', type: 'image/png', size: 2048, version: 'abc123' }
export async function m17Choose(app, name, size = 3) {
  const input = app.$('[data-file-input] input[type=file]')
  // The bundle's `FormData` is Node's (jsdom's isn't a global here), so the file is Node's too.
  const file = new File(['x'.repeat(size)], name, { type: 'image/png' })
  Object.defineProperty(input, 'files', { value: [file], configurable: true })
  input.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(20)
}

// ── Pages and record sections ───────────────────────────────────────────────────────────────────

/** A page as the manifest lists it: in the navigation, on four columns, with no filters, header actions or sections. */
const pageEntry = (extra = {}) => ({ id: 'ops', title: 'Operations', group: null, icon: null, nav: true, columns: 4, filters: [], actions: [], sections: [], ...extra })
/** A page's board section of `items`. */
const boardSection = (items, extra = {}) => ({ kind: 'board', columns: 4, flow: 'dense', poll: null, items, ...extra })
/** A page's header action: the action's manifest entry, and the labels of the resource that owns it. */
export const headerAction = (resource, schema, extra = {}) => ({ resource, action: schema.name, schema, resource_label: 'Article', resource_plural_label: 'Articles', ...extra })

export const m17Board = () => boardSection([widgetSlot('health', 'value', { title: 'Health' })])
export const m17Section = (extra = {}) => ({
  kind: 'record', section: 'settings', title: 'Shop settings', resource: 'settings', layout: { tabs: [], panels: [], wide: false }, update_schema: null, abilities: { update: true },
  fields: [field('shop_name', { type: 'string' }), field('note', { type: 'string' })], ...extra,
})
export function m17PageSchema(sections = [m17Board(), m17Section()], extra = {}) {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' })] })
  schema.resources[0].group = 'Shop'
  const importFeed = actionEntry({ name: 'import_feed', label: 'Import feed', description: 'Reads the feed.', side_effect: 'read_only', input_schema: { type: 'object', properties: {} }, target: 'standalone', placement: ['index'], approval: null })
  schema.resources[0].actions = [importFeed]
  schema.resources.push(resourceEntry({ slug: 'settings', label: 'Setting', plural_label: 'Settings', id_field: 'id', in_navigation: false, capabilities: { create: false, delete: false }, fields: [field('shop_name', { type: 'string' })], actions: [] }))
  schema.pages = [pageEntry({ group: 'Shop', actions: [headerAction('articles', importFeed)], sections, ...extra })]
  return schema
}
export const m17Item = { data: { id: 'health', kind: 'widget', title: 'Health', ranges: [], computed_at: '2026-12-05T00:00:00Z', data: { kind: 'value', value: 3, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' }, resource: null, metric: null, range: null, cached: false } }
export const m17Settings = (extra = {}) => ({ data: { shop_name: 'Mugs', note: '' }, labels: {}, version: 's1', editable: true, ...extra })
/** A section save's reply: the section, and whether the viewer may update it still. */
export const m17Saved = (extra = {}) => ({ ...m17Settings(extra), abilities: { update: true } })
/** The page API: its item, its section (GET and PATCH via `patch`), and empty lists elsewhere. */
export const m17PageApi = ({ section = () => ({ body: m17Settings() }), patch } = {}) => (method, path, body) => {
  if (path === '/pages/ops/items/health') return { body: m17Item }
  if (path === '/pages/ops/sections/settings') return method === 'PATCH' ? patch(body) : section()
  if (method === 'POST' && path.startsWith('/resources/articles/actions/')) return { body: completed() }
  return incidental(method, path)
}

// ── Record widgets ──────────────────────────────────────────────────────────────────────────────

export const m17WidgetSchema = () => {
  const schema = manifest({ fields: [field('id', { type: 'integer' }, { writable: false }), field('title', { type: 'string' }, { searchable: true })] })
  schema.resources[0].record_widgets = [{ id: 'sales', title: 'Sales', shape: 'value', span: 2, rows: 1, poll: null, ranges: ['7d', '30d'], range: '7d' }]
  schema.resources[0].depends_on = ['orders']
  return schema
}
export const m17Widget = (range = '7d') => ({ data: { id: 'sales', kind: 'widget', title: 'Sales', resource: null, metric: null, ranges: ['7d', '30d'], range, computed_at: '2026-12-05T00:00:00Z', cached: false, data: { kind: 'value', value: 12, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' } } })
/** The record API: records 1 and 2, and record 1's `sales` widget (`widget(path)` decides its reply). */
export const m17WidgetApi = (widget) => (method, path) => {
  if (/^\/resources\/articles\/records\/[12](\?|$)/.test(path)) {
    const data = { id: Number(path.split('/')[4].split('?')[0]), title: 'A' }
    return { body: method === 'GET' ? record(data) : written(data) }
  }
  if (path.startsWith('/resources/articles/records/1/widgets/sales')) return widget(path)
  return incidental(method, path)
}
export const widgetReads = (app) => app.calls.filter((call) => call.path.startsWith('/resources/articles/records/1/widgets/sales')).length

/** A Russian test catalog: some of backroom's strings and the app's own labels (with count forms). */
export const ruCatalog = () => ({
  locale: 'ru',
  name: 'Русский',
  strings: {
    'list.new_record': 'Создать: {label}',
    'list.search_placeholder': 'Поиск: {label}…',
    'list.selected': 'Выбрано: {count}',
    'action.applies_to': 'Применяется к {things}',
    'action.counted': '{count} {things}',
    'action.changes_things': 'Изменит {things}.',
    'form.details': 'Сведения',
  },
  app: {
    Article: 'Статья',
    Articles: { label: 'Статьи', count: { one: 'статья', few: 'статьи', many: 'статей', other: 'статьи' } },
    title: 'Заголовок',
    Publish: 'Опубликовать',
    'Publish these articles?': 'Опубликовать эти статьи?',
  },
})
export const ruBootstrap = { locale: 'ru', locales: [{ locale: 'en', name: 'English' }, { locale: 'ru', name: 'Русский' }], catalogUrl: '/admin/lang/ru.test.json', loadingLabel: 'Загрузка…' }

/** The i18n core of one mounted test build (shared: each mount keeps a bundle in memory), with `catalog` active. */
let sharedCore = null
export async function i18nCore(catalog) {
  sharedCore ??= (await mount('/', manifest({ fields: [] }), incidental)).dom.window.__backroomI18n
  sharedCore.setCatalog(catalog)
  return sharedCore
}

// ── Viewing the panel as someone else ───────────────────────────────────────────────────────────

export const M18B_ADMIN = 'aaaaaaaaaaaaaaaa'

// --- Board filters, cached items, stats cards, header chips and delta cells ----------------------

export const m19bFilters = () => [
  { name: 'period', label: 'Period', kind: 'dates', multiple: false, options: [], default: '30d' },
  { name: 'status', label: 'Status', kind: 'select', multiple: true, options: [{ value: 'pending', label: 'Pending' }, { value: 'paid', label: 'Paid' }, { value: 'refunded', label: 'Refunded' }], default: null },
  { name: 'channel', label: 'Channel', kind: 'select', multiple: false, options: [{ value: 'web', label: 'Web' }, { value: 'app', label: 'App' }], default: null },
]
export const m19bItem = (id, extra = {}) => ({ id, kind: 'widget', title: id, shape: 'value', span: 1, rows: 1, poll: null, ranges: [], range: null, filters: [], cache_secs: null, stats: null, ...extra })
export const m19bItems = () => [
  m19bItem('revenue', { title: 'Revenue', filters: ['period'] }),
  m19bItem('rows', { title: 'Latest orders', shape: 'table', span: 2, rows: 2, filters: ['status'], cache_secs: 120 }),
  m19bItem('pulse', { title: 'Shop pulse', shape: 'stats', span: 'full', rows: 2, cache_secs: 120, stats: 5 }),
  m19bItem('activity', { title: 'Activity', shape: 'chart', span: 2, rows: 2, filters: ['channel'] }),
]
export const m19bSchema = (items = m19bItems(), filters = m19bFilters()) => withDashboard(m10Manifest(), items, { filters })
export const ago = (minutes) => new Date(Date.now() - minutes * 60_000).toISOString()
export const envelope = (id, data, extra = {}) => ({ data: { id, kind: 'widget', title: id, resource: null, metric: null, range: null, ranges: [], computed_at: ago(5), cached: false, data, ...extra } })
export const m19bData = {
  revenue: () => envelope('revenue', { kind: 'value', value: 120, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' }),
  rows: () => envelope('rows', {
    kind: 'table',
    columns: [{ key: 'order', label: 'Order', cell: { type: 'text' } }, { key: 'change', label: 'Change', cell: { type: 'delta', format: fmt.number(1), polarity: 'higher_is_better' } }],
    rows: [['#1', 4], ['#2', -2.5], ['#3', 0], ['#4', null]], empty_text: null,
  }, { cached: true }),
  pulse: () => envelope('pulse', {
    kind: 'stats',
    stats: [
      { title: 'Orders today', card: { value: 12, format: fmt.number(), compare: { label: 'vs yesterday', value: 10, change: 20, values: null }, polarity: 'higher_is_better', label: null, tone: null, spark: null } },
      { title: 'Pending', card: { value: 3, format: fmt.number(), label: null, tone: null, compare: null, spark: null, polarity: 'higher_is_better' } },
      { title: 'Refunded', card: { value: 1, format: fmt.number(), tone: 'warning', label: null, compare: null, spark: null, polarity: 'higher_is_better' } },
    ],
  }, { cached: true }),
  activity: () => envelope('activity', {
    kind: 'chart', chart: 'bar', stacked: false, horizontal: false, x: { type: 'category' }, categories: ['Mon', 'Tue'],
    series: [{ key: 'n', label: 'Articles', values: [3, 4], tone: null }], format: fmt.number(), total: 7,
    stats: [{ label: 'Today', value: 4, format: fmt.number(), tone: null }, { label: 'This week', value: 30, format: fmt.number(), tone: 'positive' }], compare: null,
  }),
}
/** The dashboard API: each widget's envelope (`replies[id]` overrides one), empty lists elsewhere. */
export const m19bApi = (replies = {}) => (method, path) => {
  const id = /^\/widgets\/([^?]+)/.exec(path)?.[1]
  if (id) return replies[id]?.(path) ?? { body: m19bData[id]?.() ?? envelope(id, valueCard(0)) }
  return incidental(method, path)
}
export const widgetCalls = (app) => app.calls.map((call) => call.path).filter((path) => path.startsWith('/widgets/'))
export const m19bChoose = async (app, select, value) => {
  Object.getOwnPropertyDescriptor(app.dom.window.HTMLSelectElement.prototype, 'value').set.call(select, value)
  select.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(100)
}

// ── Data presentation ───────────────────────────────────────────────────────────────────────────

export const m27Slot = (id, shape = 'table', extra = {}) => ({ id, kind: 'widget', title: id, shape, span: 4, rows: 3, poll: null, ranges: [], range: null, filters: [], cache_secs: null, stats: null, ...extra })
/** Page `ops` with one board of `items` (and `extra` page fields), answered by `items` replies. */
export function m27Page(items, extra = {}) {
  return m17PageSchema([{ kind: 'board', columns: 4, flow: 'dense', poll: null, items }], { actions: [], ...extra })
}
export const m27Table = (extra = {}) => ({
  kind: 'table',
  columns: [
    { key: 'name', label: 'Name', cell: { type: 'text' } },
    { key: 'site', label: 'Site', cell: { type: 'link' } },
    { key: 'amount', label: 'Amount', cell: { type: 'number', format: fmt.number(2) } },
  ],
  rows: [
    ['Beta', { label: 'Docs', href: 'https://example.com/docs' }, '10.50'],
    ['Alpha', { label: 'Orders', href: '/admin/resources/articles?q=x' }, '9007199254740993'],
    ['Gamma', { label: 'Health', href: '/healthz' }, null],
  ],
  totals: [null, null, '9007199254741003.50'],
  empty_text: null,
  sortable: true,
  export_csv: true,
  ...extra,
})
export const m27Item = (id, data) => ({ data: widgetItem(id, data) })

export const m27Tabs = () => [
  { id: 'orders', label: 'Orders', sections: [{ kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('late', 'value')] }] },
  { id: 'links', label: 'Links', sections: [{ kind: 'board', columns: 4, flow: 'dense', poll: null, items: [m27Slot('broken', 'value')] }] },
]
export const m27TabApi = (method, path) => {
  for (const id of ['health', 'late', 'broken']) if (path.startsWith(`/pages/ops/items/${id}`)) return { body: m27Item(id, valueCard(3)) }
  return incidental(method, path)
}

export const m27Note = { type: 'object', properties: { note: { type: 'string', title: 'Note' } }, required: ['note'] }
export const m27PageAction = (name, label, extra = {}) => ({ resource: 'page.ops', action: name, resource_label: 'Operations', resource_plural_label: 'Operations', schema: actionEntry({ name, label, description: '', side_effect: 'mutating', input_schema: m27Note, target: 'standalone', placement: ['index'], approval: null, ...extra }) })

// ── Inline create, record peek and hover preload.

const cityFields = () => [field('id', { type: 'integer' }, { writable: false }), field('name', { type: 'string' }, { required: true })]
/** Articles with a `city_id` (a write picker scoped by `country_id`, created inline) and a `tags` many field; cities and tags beside them. */
export function m28bInline({ inline = true } = {}) {
  const schema = manifest({
    fields: [
      field('id', { type: 'integer' }, { writable: false }),
      field('title', { type: 'string' }),
      field('country_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'countries', display_field: 'name' } }),
      field('city_id', { type: ['integer', 'null'] }, { kind: 'relation', relation_kind: 'belongs_to', relation: { target_resource: 'cities', display_field: 'name' }, picker: { purpose: 'write', with: ['country_id'] }, create_inline: inline }),
      field('tags', { type: 'array', items: { type: 'integer' } }, { kind: 'many', relation_kind: 'many', many: { mode: 'field', max_items: 50, pivot: [], target: 'tags', detach_needs_approval_for_bots: false }, create_inline: inline }),
    ],
  })
  const extra = (slug, label, plural) => (resourceEntry({ slug, label, plural_label: plural, id_field: 'id', capabilities: { create: true, update: true, delete: true }, fields: cityFields(), actions: [] }))
  schema.resources.push(extra('cities', 'City', 'Cities'), extra('tags', 'Tag', 'Tags'))
  return schema
}
export const dialogForm = (app) => app.$$('[role=dialog] [data-inline-form] form').at(-1)
export const params = (path) => new URLSearchParams(path.split('?')[1])

/** A list of articles whose `city_id` links to a city (labelled), for the peek and the preload. */
export const towns = { 3: 'Utrecht', 4: 'Gone', 5: 'Locked' }
export function m28bLinked(api, { rows = [3], tweak, ...options } = {}) {
  const schema = m28bInline({ inline: false })
  tweak?.(schema)
  schema.resources[0].fields = schema.resources[0].fields.map((item) => ({ ...item, 'x-admin': { ...item['x-admin'], show_in_list: true } }))
  return mount('/resources/articles', schema, (method, path, body) => {
    const own = api?.(method, path, body)
    if (own) return own
    if (isRows(path)) return { body: { data: rows.map((id, index) => ({ id: index + 1, title: `Row ${index + 1}`, country_id: null, city_id: id, tags: [] })), page: 1, per_page: 25, total: rows.length, has_more: 25 < rows.length, has_more_exact: true, total_exact: (rows.length) !== null, labels: { city_id: Object.fromEntries(rows.map((id) => [id, towns[id]])) } } }
    return incidental(method, path)
  }, options)
}
export const cityLink = (app, id = 3) => app.$$('tbody a').find((link) => link.textContent === towns[id])
export const cityReads = (app, id = 3) => app.calls.filter((call) => call.method === 'GET' && call.path.startsWith(`/resources/cities/records/${id}`)).length

export const fine = (window) => {
  window.matchMedia = (query) => ({ matches: query === '(pointer: fine)', addEventListener() {}, removeEventListener() {} })
}
export const hover = async (app, link, wait = 120) => {
  link.dispatchEvent(new app.dom.window.MouseEvent('pointerover', { bubbles: true }))
  await sleep(wait)
}
export const city = { body: record({ id: 3, name: 'Utrecht' }) }

// The panel switcher, approvals visibility, app stylesheets, the banner and nav link targets.
export const m30Panels = [
  { id: 'desk', name: 'Help desk', webPath: '/desk', current: false },
  { id: 'main', name: 'Test Ops', webPath: '/admin', current: true },
]

export const m30Banner = (extra = {}) => ({ id: 'maint-1', tone: 'warning', message: 'Maintenance **tonight**.', link: { label: 'Details', href: 'https://status.example.com' }, dismissible: true, ...extra })
export const m30BannerSchema = () => {
  const schema = m10Manifest()
  schema.panel = { ...schema.panel, has_banner: true }
  return schema
}

// Top-bar navigation.

/** Dispatches a cancelable `keydown` on `element`; `true` when nothing prevented its default. */
export const m31Key = (app, element, key, extra = {}) => element.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...extra }))

/** A panel with a default group, a menu group (resources, links, a page), a group of one and a badged group. */
export const m31Manifest = (panel = {}) => {
  const schema = m10Manifest()
  const articles = schema.resources[0]
  schema.panel = { ...schema.panel, navigation: 'top_bar', group_keys: { Shop: 'shop', Ops: 'ops', Help: 'help' }, menu_order: ['Shop'], ...panel }
  // The server leaves the sidebar, its default, out.
  if (schema.panel.navigation === 'sidebar' || schema.panel.navigation === undefined) delete schema.panel.navigation
  schema.resources = [
    articles,
    resourceEntry({ ...articles, slug: 'orders', label: 'Order', plural_label: 'Orders', group: 'Shop', badge: { tone: 'info', view: null } }),
    resourceEntry({ ...articles, slug: 'refunds', label: 'Refund', plural_label: 'Refunds', group: 'Shop', badge: { tone: 'info', view: null } }),
    resourceEntry({ ...articles, slug: 'tasks', label: 'Task', plural_label: 'Tasks', group: 'Ops', badge: { tone: 'info', view: null } }),
    resourceEntry({ ...articles, slug: 'jobs', label: 'Job', plural_label: 'Jobs', group: 'Ops' }),
    resourceEntry({ ...articles, slug: 'hidden', label: 'Hidden', plural_label: 'Hiddens', group: 'Ops', in_navigation: false }),
  ]
  schema.nav = [
    { key: '0', label: 'Storefront', group: 'Shop', icon: null, href: 'https://shop.example.com', external: true, spa: null, new_tab: true },
    { key: '1', label: 'Docs', group: 'Help', icon: null, href: 'https://docs.example.com', external: true, spa: null, new_tab: true },
    { key: '2', label: 'All orders', group: 'Shop', icon: null, href: '/admin/resources/orders', external: false, spa: '/resources/orders', new_tab: false },
  ]
  schema.pages = [pageEntry({ id: 'sales', title: 'Sales', group: 'Shop' })]
  return schema
}
const m31Badge = (count, tone) => ({ count, exact: true, tone, view: null, label: null })
export const m31Api = (extra = () => null) => (method, path) =>
  extra(method, path)
  ?? (path === '/badges' ? { body: { data: { orders: m31Badge(3, 'warning'), refunds: m31Badge(1, 'critical'), tasks: m31Badge(2, 'warning') }, pages: {} } }
    : /^\/resources\/[a-z]+(\?|$)/.test(path) ? { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {} } }
      : incidental(method, path))
/** The top bar's centre nav: each direct link or group trigger, by its text. */
export const m31Bar = (app) => app.$('header nav[aria-label="Navigation"]')
export const m31Trigger = (app, title) => [...m31Bar(app).querySelectorAll('button[aria-haspopup=menu]')].find((button) => button.textContent.startsWith(title))

// ── Action file inputs and artifacts ────────────────────────────────────────────────────────────

const m29File = { image: false, accept: ['application/zip', 'text/csv'], extensions: ['zip', 'csv'], max_size: 1000, public: false }
const m29Wire = { type: 'object', required: ['upload'], additionalProperties: false, properties: { upload: { type: 'string' } } }
export const m29Single = (target) => ({ ...m29Wire, title: 'Price list', 'x-admin': { kind: 'file', target, file: m29File } })
export const m29List = (target, max = 3) => ({ type: 'array', title: 'Documents', minItems: 1, maxItems: max, items: { ...m29Wire, 'x-admin': { kind: 'file', target, file: { ...m29File, multiple: true, max_files: max, min_files: 1 } } } })
export const m29Import = (extra = {}) => (actionEntry({
  name: 'import_prices', label: 'Import prices', side_effect: 'mutating', target: 'standalone', placement: ['index'],
  input_schema: { type: 'object', properties: { file: m29Single('@import_prices.file'), note: { type: 'string', title: 'Note' } }, required: ['file'] }, ...extra,
}))
/** An upload API: each `POST /uploads` gets the next token; `fail` answers instead when given. */
export function m29Uploads(fail = null) {
  let count = 0
  return (method, path) => {
    if (method !== 'POST' || path !== '/uploads') return null
    if (fail) return fail
    count += 1
    return { status: 201, body: { upload: `upl_${count}`, name: 'f', type: 'text/plain', size: 3, expires_at: '2030-01-01T00:00:00Z' } }
  }
}
export async function m29Choose(app, names, scope = '[role=dialog]') {
  const input = app.$(`${scope} [data-action-files] input[type=file]`)
  const files = names.map((name) => new File(['x'.repeat(3)], name, { type: 'text/csv', lastModified: 1_700_000_000_000 }))
  Object.defineProperty(input, 'files', { value: files, configurable: true })
  input.dispatchEvent(new app.dom.window.Event('change', { bubbles: true }))
  await sleep(20)
  return files
}
export const m29UploadCalls = (app) => app.calls.filter((call) => call.path === '/uploads')
export async function m29OpenImport(app) {
  await app.click(app.$('main button[aria-label="More"]'))
  await app.click(app.$$('[role=menuitem]').find((item) => item.textContent === 'Import prices'))
}

/** The approvals schema with `import_prices` declaring `file` (one) and `docs` (a list) as uploads. */
export function m29ApprovalSchema() {
  const schema = m11Schema()
  schema.resources[0].actions.push(m29Import({
    input_schema: { type: 'object', properties: { file: m29Single('@import_prices.file'), docs: m29List('@import_prices.docs'), note: { type: 'string' }, meta: { type: 'object' } } },
  }))
  return schema
}

// --- Extensions -----------------------------------------------------------------------------------

/** The bootstrap of a panel whose extension `ext` declares `elements`. */
export const m32Boot = (elements, extra = {}) => ({ extensions: [{ id: 'ext', elements, stylesheets: ['/vendor/backroom/ext/main/ext/a.css?id=h1'] }], ...extra })

/**
 * Defines `tag` in `window`: each of `names` is an accessor that records its sets (`el.sets`) and
 * values (`el.values`); `connectedCallback` snapshots them (`el.atConnect`). `hooks` may throw.
 */
export function m32Define(window, tag, names, hooks = {}) {
  class Recorded extends window.HTMLElement {
    constructor() {
      super()
      this.values = {}
      this.sets = []
      hooks.construct?.(this)
    }
    connectedCallback() {
      this.atConnect = { ...this.values }
      hooks.connect?.(this)
    }
  }
  for (const name of names) {
    Object.defineProperty(Recorded.prototype, name, {
      configurable: true,
      get() { return this.values[name] },
      set(value) {
        hooks.set?.(this, name, value)
        this.sets.push(name)
        this.values[name] = value
      },
    })
  }
  window.customElements.define(tag, Recorded)
  return Recorded
}

/** Waits up to `ms` for `check` to hold. */
export async function m32Until(check, ms = 2000) {
  for (let waited = 0; !check() && waited < ms; waited += 20) await sleep(20)
}

/** The rejection's `name` and `code`, or `resolved`. */
export const m32Refusal = (promise) => promise.then(() => 'resolved', (error) => `${error?.name}:${error?.code}`)

export const M32_FIELD_PROPS = ['value', 'schema', 'disabled', 'readOnly', 'invalid', 'required', 'labels', 'context', 'host']

export const M32_PAGE_PROPS = ['page', 'tabs', 'filters', 'items', 'sections', 'actions', 'context', 'host']

/** Page `ops` with element `ext-page`: a shared board and record section, two tabs, an action group and an inline group. */
export function m32PageSchema(extra = {}) {
  const group = { kind: 'actions', id: 'tools', label: 'Tools', inline: false, actions: [m27PageAction('check', 'Check')] }
  const inline = { kind: 'actions', id: 'quick', label: null, inline: true, actions: [m27PageAction('note', 'Note'), m27PageAction('check', 'Check')] }
  return m17PageSchema([m17Board(), m17Section(), group, inline], { tabs: m27Tabs(), element: 'ext-page', ...extra })
}

export const m32PageApi = ({ patch, section } = {}) => (method, path, body) => {
  if (path === '/pages/ops/sections/settings') return method === 'PATCH' ? patch(body) : section?.() ?? { body: m17Settings() }
  return m27TabApi(method, path)
}

/** `m32Refusal`, or `pending` if the call hasn't settled within `ms`. */
export const m32RefusalSoon = (promise, ms = 500) => Promise.race([m32Refusal(promise), sleep(ms).then(() => 'pending')])
export const m32Dialog = (app) => app.$$('[role=dialog]').at(-1) ?? null
export const m32DialogButton = (app, text) => [...(m32Dialog(app)?.querySelectorAll('button') ?? [])].find((button) => button.textContent.trim() === text)
/** Settles `promise` into `{ value }`, or `pending` while it hasn't. */
export function m32Watch(promise) {
  const seen = { state: 'pending' }
  promise.then((value) => Object.assign(seen, { state: 'resolved', value }), (error) => Object.assign(seen, { state: 'rejected', error }))
  return seen
}

// --- Semantic landmarks and the shell element ------------------------------------------------------

/**
 * jsdom has no layout: an element is visible unless it or an ancestor is `hidden` or inline
 * `display: none`, and with `visibilityProperty`, inline `visibility: hidden` or `.invisible`.
 */
export function m33Visible(window) {
  window.Element.prototype.checkVisibility = function checkVisibility(options = {}) {
    for (let node = this; node; node = node.parentElement) {
      if (node.hidden || node.style?.display === 'none') return false
      if (options.visibilityProperty && (node.style?.visibility === 'hidden' || node.classList?.contains('invisible'))) return false
    }
    return true
  }
}
/** The elements whose landmark is `key`, in document order (compared by attribute, never a selector). */
export const m33All = (app, key, root = app.dom.window.document) => [...root.querySelectorAll('[data-backroom-target]')].filter((element) => element.getAttribute('data-backroom-target') === key)
export const m33One = (app, key, root) => {
  const found = m33All(app, key, root)
  assert.equal(found.length, 1, `one ${key}: ${found.length}`)
  return found[0]
}

/** The top-bar panel with the orders actions, a View-as resource, a dashboard and a page with a widget and a header action. */
export function m33Manifest(panel = {}) {
  const schema = m31Manifest(panel)
  schema.actor = { ...schema.actor, can_impersonate: true }
  const orders = schema.resources.find((resource) => resource.slug === 'orders')
  orders.view_as = { read_only: true }
  const importFeed = orders.actions.find((action) => action.name === 'import_feed')
  schema.pages = [pageEntry({
    id: 'sales', title: 'Sales', group: 'Shop',
    actions: [headerAction('orders', importFeed, { resource_label: 'Order', resource_plural_label: 'Orders' })],
    sections: [boardSection([widgetSlot('health', 'value')])],
  })]
  return withDashboard(schema, [widgetSlot('sales', 'value'), widgetSlot('mix', 'stats', { stats: 2 })])
}
export const m33Api = (extra = () => null) => m31Api((method, path) => {
  const own = extra(method, path)
  if (own) return own
  if (/^\/resources\/orders(\?|$)/.test(path)) return { body: { data: rows3(), page: 1, per_page: 25, total: 3, has_more: false, has_more_exact: true, total_exact: true, labels: {}, impersonatable: ['1'], ...offering(rows3(), ['publish', 'feature']) } }
  if (/^\/resources\/[a-z]+\/records\/\d+$/.test(path)) return { body: record(article({ id: Number(path.split('/')[4]) }), { can_impersonate: true }) }
  if (path.startsWith('/widgets/') || path.startsWith('/pages/sales/items/')) return { body: { data: widgetItem(path.split('/').at(-1).split('?')[0], valueCard(1)) } }
  return null
})

export const M33_SHELL_PROPS = ['route', 'actor', 'context', 'host']
/** `schema` with shell elements `tags`. */
export const m33WithShell = (schema, tags) => ({ ...schema, panel: { ...schema.panel, shell_elements: tags } })
/**
 * Mounts `path` with shell element `tags` declared in the bootstrap and listed in the manifest.
 * `defined` tags are defined before the bundle; each records its constructions in `window.__m33Made`
 * and its `backroom-revoked` events on `el.events`. `schema` may be a function (a reload reads it again).
 */
export async function m33ShellApp(path = '/', { tags = ['ext-tour'], defined = tags, schema, api, hooks = {}, before, wait = true } = {}) {
  const given = schema ?? m33WithShell(m33Manifest(), tags)
  const app = await mount(path, given, m33Api(api ?? (() => null)), {
    bootstrap: m32Boot(tags),
    before: (window) => {
      m33Visible(window)
      window.__m33Made = []
      for (const tag of defined) {
        m32Define(window, tag, M33_SHELL_PROPS, {
          ...hooks,
          construct(el) {
            window.__m33Made.push(el)
            el.events = []
            el.addEventListener('backroom-revoked', (event) => el.events.push(event))
            hooks.construct?.(el)
          },
        })
      }
      before?.(window)
    },
  })
  if (wait && defined.length) await m32Until(() => app.$(defined[0]))
  return app
}

// ---------------------------------------------------------------------------------------------
// Craft: cursors, motion, tooltips, popover bounds, shortcuts and the header slot.

/** Every element's box at `rect` (jsdom lays nothing out): a trigger near the window's bottom. */
export const atRect = (rect) => (window) => {
  window.HTMLElement.prototype.getBoundingClientRect = function () {
    return { x: rect.left, y: rect.top, width: rect.right - rect.left, height: rect.bottom - rect.top, toJSON() {}, ...rect }
  }
}
export const LOW = { top: 600, bottom: 632, left: 100, right: 200 }

export const roundThreeFields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: false }),
  field('title', { type: 'string' }, { show_in_list: true }),
  field('domain', { type: 'string' }, { show_in_list: true }),
  field('product', { type: 'string' }, { show_in_list: true }),
  field('quantity', { type: 'integer' }, { show_in_list: true, kind: 'integer' }),
  field('status', { type: 'string', enum: ['pending', 'paid'] }, { show_in_list: true }),
  field('total', { type: 'integer' }, { show_in_list: true, kind: 'integer', display: { type: 'currency', code: 'EUR', minor_units: true } }),
]
export const roundThreeRow = { id: 1, title: 'A-1', domain: 'example.net', product: 'Mug', quantity: 2, status: 'paid', total: 3120 }

// ── DX polish 2: boolean words, empty labels, the pinned row menu ────────────────────────────────

export const dx2Fields = () => [
  field('id', { type: 'integer' }, { writable: false, show_in_list: true, kind: 'integer' }),
  field('visible', { type: 'boolean', oneOf: [{ const: true, title: 'Visible' }, { const: false, title: 'Hidden' }] }, { show_in_list: true, filterable: true, kind: 'bool' }),
  field('active', { type: 'boolean' }, { show_in_list: true, kind: 'bool', display: { type: 'badge', tones: [[true, 'positive'], [false, 'neutral']] } }),
  field('stocked', { type: 'boolean', oneOf: [{ const: true, title: 'In stock' }, { const: false, title: 'Sold out' }] }, { show_in_list: true, kind: 'bool', display: { type: 'badge', tones: [[true, 'positive'], [false, 'critical']] } }),
  field('plain', { type: 'boolean' }, { show_in_list: true, kind: 'bool' }),
  field('owner', { type: ['string', 'null'] }, { show_in_list: true, kind: 'string', hints: { empty_label: 'Unassigned' } }),
  field('customer_name', { type: ['string', 'null'] }, { kind: 'string', read_only: true, writable: false, show_in_list: true, via: { resource: 'articles', field: 'id', hops: 1 }, hints: { empty_label: 'Guest' } }),
  field('note', { type: ['string', 'null'] }, { show_in_list: true, kind: 'string' }),
]
export const dx2Rows = () => [
  { id: 1, visible: true, active: true, stocked: true, plain: true, owner: 'Ann', customer_name: 'Bo', note: 'n' },
  { id: 2, visible: false, active: false, stocked: false, plain: false, owner: null, customer_name: null, note: null },
]
/** Gives jsdom a laid-out chart: each SVG sits at (100, 100) at its own size, and a tip is 150 × 80. */
export const layOutCharts = (window) => {
  window.SVGElement.prototype.getBoundingClientRect = function () {
    const [, , width = 0, height = 0] = (this.getAttribute('viewBox') ?? '').split(' ').map(Number)
    return { left: 100, top: 100, right: 100 + width, bottom: 100 + height, width, height, x: 100, y: 100, toJSON() {} }
  }
  for (const [name, value] of [['offsetWidth', 150], ['offsetHeight', 80]]) {
    Object.defineProperty(window.HTMLElement.prototype, name, { configurable: true, get() { return this.classList?.contains('ts-chart-tooltip') ? value : 0 } })
  }
}
/** Steps through a chart's columns from the keyboard and reads where the tip landed at each. */
export const walkTip = async (app, slot, steps) => {
  const svg = app.$(`[data-slot="${slot}"] .chart-view svg.ts-chart`)
  svg.focus()
  svg.dispatchEvent(new app.dom.window.FocusEvent('focusin', { bubbles: true }))
  await sleep(20)
  const seen = []
  for (let step = 0; step < steps; step += 1) {
    svg.dispatchEvent(new app.dom.window.KeyboardEvent('keydown', { key: step ? 'ArrowRight' : 'Home', bubbles: true }))
    await sleep(20)
    const tip = app.$('.chart-tip')
    seen.push({
      shown: Boolean(tip && !tip.hidden),
      left: Number.parseFloat(tip?.style.left), top: Number.parseFloat(tip?.style.top), side: tip?.dataset.placement,
      label: tip?.getAttribute('aria-label') ?? '',
    })
  }
  return { svg, seen }
}
/** A bell notice. */
export function notice(id, extra = {}) {
  return { id, title: `Notice ${id}`, body: null, title_i18n: null, body_i18n: null, tone: 'info', link: null, target: null, run_id: null, approval_id: null, sender: null, read: false, created_at: new Date().toISOString(), ...extra }
}
/** A key pressed on `element` (the focused one unless given). */
export const press = async (app, key, element = app.dom.window.document.activeElement ?? app.dom.window.document.body, extra = {}) => {
  const event = new app.dom.window.KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...extra })
  element.dispatchEvent(event)
  await sleep(40)
  return event
}
/** "+ Filter", then `label`'s row in its menu (a filter enters its panel; a toggle flips). */
export const addFilter = async (app, label) => {
  if (!app.$('[role=menu]')) await app.click(app.$('button[aria-label="Add filter"]'))
  await app.click(app.$$('[role=menu] button').find((item) => rowText(item) === label))
}
/** A menu row's own text: an active filter's row also says what it is set to, after its label. */
export const rowText = (row) => (row.querySelector('[data-row-label]') ?? row).textContent.trim()
/** The open filter panel. */
export const filterPanel = (app) => app.$('[data-filter-panel]')
/** A control of the open filter panel by its text. */
export const panelButton = (app, text) => [...(filterPanel(app)?.querySelectorAll('button') ?? [])].find((button) => button.textContent.trim() === text)
/** A dashboard with element `ext-host`; `schema` may be a function (a manifest reload reads it again). */
export async function m32ModalApp(api = () => undefined, { schema = m32ModalSchema(), path = '/' } = {}) {
  const app = await mount(path, schema, (method, asked, body) => {
    if (asked.startsWith('/widgets/w')) return { body: { data: widgetItem('w', valueCard(1)) } }
    return api(method, asked, body) ?? (asked.startsWith('/audit') ? { body: auditPage([]) } : incidental(method, asked))
  }, { bootstrap: m32Boot(['ext-host']), before: (window) => m32Define(window, 'ext-host', M32_WIDGET_PROPS) })
  await m32Until(() => app.$('ext-host'))
  return { app, host: app.$('ext-host').values.host }
}
export const M32_WIDGET_PROPS = ['data', 'shape', 'loading', 'error', 'meta', 'context', 'host']
export function m32ModalSchema() {
  const schema = withDashboard(m10Manifest(), [widgetSlot('w', 'value', { element: 'ext-host' })])
  schema.resources[0].actions.push(actionEntry({ name: 'rotate', label: 'Rotate key', description: '', side_effect: 'mutating', input_schema: { type: 'object', properties: {} }, target: 'records', placement: ['detail'], reveals: true, approval: null }))
  return schema
}

// JSDOM dispatches key events but leaves their default actions to the test.
// Walk the same tab stops as the dialog trap, respecting canceled key presses.
export async function tabTo(app, target) {
  const { document, __backroomFocus } = app.dom.window
  const stops = __backroomFocus.tabStops(document).filter((node) => !node.closest('[inert], [hidden]') && node.tabIndex >= 0)
  assert.ok(stops.includes(target), 'reachable by Tab')
  const previous = stops[stops.indexOf(target) - 1]
  previous?.focus()
  if (!(await press(app, 'Tab')).defaultPrevented) stops[stops.indexOf(document.activeElement) + 1]?.focus()
  assert.ok(document.activeElement === target)
}

export async function enterOn(app, target) {
  await tabTo(app, target)
  if (!(await press(app, 'Enter')).defaultPrevented) await app.click(target)
}
