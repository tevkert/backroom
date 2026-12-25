// Cache keys and URLs shared by route preloads and the pages they commit, so a preload
// and its page share one in-flight request. A key is `kind` + `resource` + rest; `resource` is
// `''` when the data belongs to no resource.

import { apiPath } from '../api/paths'

export type Key = readonly string[]

/**
 * The query part of a list-like serialized key (`kind`, `resource`, `query`): what the shown data
 * was asked with, so text beside it can describe that data rather than the URL's next query.
 */
export const queryOfKey = (dataKey: string): string => dataKey.split('\u001f')[2] ?? ''

/** A list page: the API query exactly as the page sends it. */
export const listKey = (slug: string, query: string): Key => ['list', slug, query]
export const listUrl = (slug: string, query: string) => apiPath.list(slug, query)

/** A record, with whatever `with=` / `fields=` it is asked with. */
export const recordKey = (slug: string, id: string, rest = ''): Key => ['record', slug, id, rest]
export const recordUrl = (slug: string, id: string, rest = '') => apiPath.record(slug, id, rest)

/** The resource a dashboard item reads: a metric's resource, or `''` for a widget. */
export function itemResource(id: string): string {
  return id.startsWith('metric:') ? id.split(':')[1] ?? '' : ''
}

const ranged = (range: string | null) => (range ? `?range=${encodeURIComponent(range)}` : '')

/** `range` and an item's own filter pairs (from `filterPairs`) as a query string. */
const itemQuery = (range: string | null, filters: string) => {
  const query = [range ? `range=${encodeURIComponent(range)}` : '', filters].filter(Boolean).join('&')
  return query ? `?${query}` : ''
}

/**
 * A dashboard item (a widget or a dashboard metric) in `range` (`''`: its default) with the values
 * of the board filters it reads (a filter it doesn't read never changes its key).
 */
export const itemKey = (id: string, range: string | null, filters = ''): Key => ['item', itemResource(id), id, range ?? '', filters]
export const itemUrl = (id: string, range: string | null, filters = '') => `/widgets/${encodeURIComponent(id)}${itemQuery(range, filters)}`

/** A Refresh's one-shot URL, which bypasses the item's cache and writes to its normal key. */
export const freshUrl = (url: string) => `${url}${url.includes('?') ? '&' : '?'}fresh=1`

// Pages and record widgets.

/** A page's item: the dashboard's `item` key with `<page>/<id>`, so its identity is `item:<page>/<id>`. */
export const pageItemKey = (page: string, id: string, range: string | null, filters = ''): Key => ['item', itemResource(id), `${page}/${id}`, range ?? '', filters]
export const pageItemUrl = (page: string, id: string, range: string | null, filters = '') =>
  `/pages/${encodeURIComponent(page)}/items/${encodeURIComponent(id)}${itemQuery(range, filters)}`

/** A page's record section; `resource` is its slug, so a write to it refetches the section. */
export const sectionKey = (resource: string, page: string, section: string): Key => ['section', resource, page, section]
export const sectionUrl = (page: string, section: string) => `/pages/${encodeURIComponent(page)}/sections/${encodeURIComponent(section)}`
/** A section's identity (`section:<page>:<section>`, each part encoded). */
export const sectionIdentity = (page: string, section: string) => `section:${encodeURIComponent(page)}:${encodeURIComponent(section)}`

/** A record widget of record `id` in `range`. */
export const recordWidgetKey = (slug: string, id: string, widget: string, range: string | null): Key => ['rwidget', slug, id, widget, range ?? '']
export const recordWidgetUrl = (slug: string, id: string, widget: string, range: string | null) =>
  apiPath.widget(slug, id, widget, ranged(range))

/** `range` and a synced item's list query (`filterSearch`, without its `?`) as a query string. */
const listedQuery = (range: string | null, list: string) => {
  const query = [range ? `range=${encodeURIComponent(range)}` : '', list].filter(Boolean).join('&')
  return query ? `?${query}` : ''
}

/**
 * One metric card of a resource's strip, after a range switch or for a poll. `list` is the list's
 * query for a synced metric, `''` when the list has none, and `null` for an unsynced
 * one, which keeps its key across list changes. A synced card's key always has five parts, so its
 * poll is merged only into the strip of its own list query (`data.ts`).
 */
export const metricKey = (slug: string, name: string, range: string | null, list: string | null = null): Key =>
  list === null ? ['metric', slug, name, range ?? ''] : ['metric', slug, name, range ?? '', list]
export const metricUrl = (slug: string, name: string, range: string | null, list: string | null = null) =>
  `/metrics/${slug}/${encodeURIComponent(name)}${listedQuery(range, list ?? '')}`

/** A resource's whole metric strip: one request for every card, with the list's query when a card is synced. */
export const metricsKey = (slug: string, list = ''): Key => (list ? ['metrics', slug, list] : ['metrics', slug])
export const metricsUrl = (slug: string, list = '') => `/metrics/${slug}${listedQuery(null, list)}`

/** A list widget in `range`; `list` is the list's query for a synced one, `''` otherwise. */
export const listWidgetKey = (slug: string, id: string, range: string | null, list = ''): Key => ['lwidget', slug, id, range ?? '', list]
export const listWidgetUrl = (slug: string, id: string, range: string | null, list = '') =>
  apiPath.listWidget(slug, id, listedQuery(range, list))

/** The dashboard's governance numbers. */
export const governanceKey = (): Key => ['governance', '']
export const governanceUrl = () => '/governance'

/** The approvals inbox (`query` is the API query). */
export const approvalsKey = (query: string): Key => ['approvals', '', query]
/** The audit log (`query` is the API query). */
export const auditKey = (query: string): Key => ['audit', '', query]
/** The tokens list. */
export const tokensKey = (): Key => ['tokens', '']

// Runs, the inbox, notices, and computed action options.

/** A runs list (`query` is the API query). */
export const runsKey = (query: string): Key => ['runs', '', query]
export const runsUrl = (query: string) => `/runs${query}`
/** One run. */
export const runKey = (id: string): Key => ['run', '', id]
export const runUrl = (id: string) => `/runs/${encodeURIComponent(id)}`
/** The header's counts: approvals waiting, unread notices, active runs. */
export const inboxKey = (): Key => ['inbox', '']
/** A page of the bell's notices, older than `before` (`null`: the newest). */
export const notificationsKey = (before: string | null): Key => ['notifications', '', before ?? '']
export const notificationsUrl = (before: string | null) => `/notifications?${before ? `before=${encodeURIComponent(before)}&` : ''}limit=20`
/** The values a computed action input offers. */
export const actionOptionsKey = (slug: string, name: string, input: string): Key => ['options', slug, name, input]
export const actionOptionsUrl = (slug: string, name: string, input: string) => apiPath.action(slug, name, `/options/${encodeURIComponent(input)}`)
