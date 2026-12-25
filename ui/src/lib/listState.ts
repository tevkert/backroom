export interface Condition {
  field: string
  /** The operator; `''` for a named filter's one value (`filter[name]=v`). */
  op: string
  value: string
}

export interface ListState {
  q: string
  sort: string | null
  page: number
  perPage: number | null
  conditions: Condition[]
  /** A preset view (`view=…`), or `null` for "All". */
  view?: string | null
  /** The Deleted view (`trashed=only`) of a soft-deleting resource. */
  trashed?: 'only' | null
  /** The field the rows are grouped by (`group_by=field` or `field:unit`). */
  groupBy?: string | null
}

const FILTER = /^filter\[([^\]]+)\](?:\[([^\]]+)\])?$/

/** Reads the list's URL state; `named` are the named filters, whose bare values stay bare. */
export function parseListState(search: string, named: ReadonlySet<string> = new Set()): ListState {
  const params = new URLSearchParams(search)
  const conditions: Condition[] = []
  for (const [key, value] of params) {
    const found = FILTER.exec(key)
    if (found) conditions.push({ field: found[1], op: found[2] ?? (named.has(found[1]) ? '' : 'eq'), value })
  }
  const page = Number(params.get('page'))
  const perPage = Number(params.get('per_page'))
  return {
    q: params.get('q') ?? '',
    sort: params.get('sort') || null,
    page: Number.isInteger(page) && page > 1 ? page : 1,
    perPage: Number.isInteger(perPage) && perPage > 0 ? perPage : null,
    conditions,
    view: params.get('view') || null,
    trashed: params.get('trashed') === 'only' ? 'only' : null,
    groupBy: params.get('group_by') || null,
  }
}

/** The URL (and API) query for `state`, defaults omitted; `''` when nothing is set. */
export function listSearch(state: ListState): string {
  const params = new URLSearchParams()
  if (state.view) params.set('view', state.view)
  if (state.q) params.set('q', state.q)
  if (state.sort) params.set('sort', state.sort)
  if (state.page > 1) params.set('page', String(state.page))
  if (state.perPage) params.set('per_page', String(state.perPage))
  for (const condition of state.conditions) {
    params.append(condition.op ? `filter[${condition.field}][${condition.op}]` : `filter[${condition.field}]`, condition.value)
  }
  if (state.trashed) params.set('trashed', state.trashed)
  if (state.groupBy) params.set('group_by', state.groupBy)
  const text = params.toString()
  return text ? `?${text}` : ''
}

/** The query that selects the rows (view, search, filters): the count's and the tab counts' key. */
export function filterSearch(state: ListState): string {
  return listSearch({ ...state, sort: null, page: 1, perPage: null, groupBy: null })
}

/** Joins a list in the reversible URL encoding: `\` is `\\` and `,` is `\,` inside an element. */
export function joinList(items: string[]): string {
  return items.map((item) => item.replace(/\\/g, '\\\\').replace(/,/g, '\\,')).join(',')
}

/** Splits a URL list on unescaped commas, unescaping each element. */
export function splitList(text: string): string[] {
  const items: string[] = []
  let current = ''
  for (let index = 0; index < text.length; index++) {
    const char = text[index]
    if (char === '\\' && index + 1 < text.length) {
      current += text[++index]
    } else if (char === ',') {
      items.push(current)
      current = ''
    } else {
      current += char
    }
  }
  items.push(current)
  return items
}

// Day filters on instants are half-open ranges in the viewer's timezone. The same `startOfDay`
// encodes and decodes, so a day that starts at 01:00 (a DST jump) still reads back as a day.

/** A calendar day (`YYYY-MM-DD`). */
export const isDay = (text: string) => /^\d{4}-\d{2}-\d{2}$/.test(text)

/** Local midnight of a calendar date; unlike `new Date(y, m, d)`, years 0–99 stay as given. */
export function civilDate(year: number, monthIndex: number, date: number): Date {
  const day = new Date(2000, 0, 1)
  day.setFullYear(year, monthIndex, date)
  return day
}

/** `YYYY-MM-DD` → the first instant of that day where the viewer is. */
export function startOfDay(day: string): Date {
  const [year, month, date] = day.split('-').map(Number)
  return civilDate(year, month - 1, date)
}

export function addDays(day: string, count: number): string {
  const start = startOfDay(day)
  return localDay(civilDate(start.getFullYear(), start.getMonth(), start.getDate() + count))
}

/** The viewer's calendar day of `instant`. */
export function localDay(instant: Date): string {
  const pad = (value: number, width = 2) => String(value).padStart(width, '0')
  return `${pad(instant.getFullYear(), 4)}-${pad(instant.getMonth() + 1)}-${pad(instant.getDate())}`
}

export type DayKind = 'timestamp' | 'date_time'

/** A bound of `day`'s start for an instant (`timestamp`) or civil (`date_time`) field. */
export function dayBound(kind: DayKind, day: string): string {
  return kind === 'timestamp' ? startOfDay(day).toISOString() : `${day}T00:00:00`
}

/** The day whose start is exactly `bound`, or `null` when `bound` isn't a day's start. */
export function boundDay(kind: DayKind, bound: string): string | null {
  if (kind === 'date_time') {
    const found = /^(\d{4}-\d{2}-\d{2})T00:00(?::00(?:\.0+)?)?$/.exec(bound)
    return found ? found[1] : null
  }
  const instant = new Date(bound)
  if (Number.isNaN(instant.getTime())) return null
  const day = localDay(instant)
  return startOfDay(day).getTime() === instant.getTime() ? day : null
}

export type DayOp = 'on' | 'before' | 'after' | 'between'

/** The conditions for a day filter on an instant or civil date-time field. */
export function dayConditions(field: string, kind: DayKind, op: DayOp, from: string, to?: string): Condition[] {
  const bound = (day: string) => dayBound(kind, day)
  switch (op) {
    case 'on':
      return [{ field, op: 'gte', value: bound(from) }, { field, op: 'lt', value: bound(addDays(from, 1)) }]
    case 'before':
      return [{ field, op: 'lt', value: bound(from) }]
    case 'after':
      return [{ field, op: 'gte', value: bound(addDays(from, 1)) }]
    case 'between':
      return [{ field, op: 'gte', value: bound(from) }, { field, op: 'lt', value: bound(addDays(to ?? from, 1)) }]
  }
}

/** Reads a field's day conditions back as a day filter, or `null` when they aren't day bounds. */
export function readDays(kind: DayKind, conditions: Condition[]): { op: DayOp; from: string; to?: string } | null {
  const gte = conditions.find((condition) => condition.op === 'gte')
  const lt = conditions.find((condition) => condition.op === 'lt')
  if (conditions.length !== [gte, lt].filter(Boolean).length) return null
  const start = gte ? boundDay(kind, gte.value) : null
  const end = lt ? boundDay(kind, lt.value) : null
  if ((gte && !start) || (lt && !end)) return null
  if (start && end) {
    const last = addDays(end, -1)
    return last === start ? { op: 'on', from: start } : { op: 'between', from: start, to: last }
  }
  if (start) return { op: 'after', from: addDays(start, -1) }
  if (end) return { op: 'before', from: end }
  return null
}
