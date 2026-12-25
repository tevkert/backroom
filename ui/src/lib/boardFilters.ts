// Board filter values in the page's query string, in the API's own `filter[name]=…` form.
// A name absent from the query takes its default; an empty value clears it (no period, or every
// option). The values an item's data key and URL carry are only those of the filters it reads.
import type { BoardFilterDef } from '../api/types'

/**
 * The filters set in the query: name → wire text (`''` clears). Names not here take their default.
 * Always a null-prototype dictionary (`values()`), so a filter named `constructor` or `__proto__`
 * reads and writes its own entry.
 */
export type BoardValues = Readonly<Record<string, string>>

/** A null-prototype copy of `from`. */
export function values(from: BoardValues = {}): Record<string, string> {
  return Object.assign(Object.create(null) as Record<string, string>, from)
}

/** `name`'s own value in `from`, never an inherited member. */
export const own = (from: BoardValues, name: string): string | undefined => (Object.hasOwn(from, name) ? from[name] : undefined)

/** The presets the dates select offers, before "Custom…". */
export const DATE_PRESETS = ['today', '7d', '30d', '90d', 'mtd', 'qtd', 'ytd'] as const

const DAY = /^\d{4}-\d{2}-\d{2}$/

/** A `YYYY-MM-DD` that names a real day, as UTC midnight (ms), or `null`. */
function dayMs(text: string): number | null {
  if (!DAY.test(text)) return null
  const ms = Date.parse(`${text}T00:00:00Z`)
  return Number.isNaN(ms) || new Date(ms).toISOString().slice(0, 10) !== text ? null : ms
}

/** The longest range in days the server takes (`metric::MAX_DAYS`). */
export const MAX_DAYS = 730

/** An explicit range's days, both ends inclusive, or `null` when it isn't one. */
export function explicitRange(text: string): { start: string; end: string } | null {
  const [start, end, extra] = text.split('..')
  if (extra !== undefined || start === undefined || end === undefined) return null
  const from = dayMs(start)
  const to = dayMs(end)
  if (from === null || to === null || to < from) return null
  const days = (to - from) / 86_400_000 + 1
  // The server needs the day after the end, so the last representable day can't end a range.
  return days <= MAX_DAYS && end < '9999-12-31' ? { start, end } : null
}

/** Whether `text` is a dates value the server takes: a preset other than `all`, or explicit days. */
export function validDates(text: string): boolean {
  if (text === 'today' || text === 'mtd' || text === 'qtd' || text === 'ytd') return true
  const days = /^([1-9]\d{0,2})d$/.exec(text)
  if (days) return Number(days[1]) <= MAX_DAYS
  return explicitRange(text) !== null
}

/** A board filter option value's rule (1–64 of `A-Za-z0-9_.:-`). */
const OPTION_VALUE = /^[A-Za-z0-9_.:-]{1,64}$/

/**
 * A select's values in option order, deduplicated; `null` when one isn't an option or a single
 * select has several. A provider's values aren't known here: any value under the option
 * rule passes, in the given order, and the server checks it against the offered ones.
 */
function canonicalSelect(filter: BoardFilterDef, values: readonly string[]): string[] | null {
  if (filter.options === 'dynamic') {
    if (values.some((value) => !OPTION_VALUE.test(value))) return null
    const chosen = values.filter((value, index) => values.indexOf(value) === index)
    return !filter.multiple && chosen.length > 1 ? null : chosen
  }
  const known = filter.options.map((option) => option.value)
  if (values.some((value) => !known.includes(value))) return null
  const chosen = known.filter((value) => values.includes(value))
  return !filter.multiple && chosen.length > 1 ? null : chosen
}

/** `text`'s canonical wire form for `filter`, `''` for a clear, or `null` when the server would refuse it. */
export function canonical(filter: BoardFilterDef, text: string): string | null {
  if (text === '') return ''
  if (filter.kind === 'dates') return validDates(text) ? text : null
  // A single select's value is one option, never split (`open,open` is refused, as the API does).
  return canonicalSelect(filter, filter.multiple ? text.split(',') : [text])?.join(',') ?? null
}

/** The default's wire text (`''`: none). */
export function defaultText(filter: BoardFilterDef): string {
  const value = filter.default
  if (value === null || value === undefined) return ''
  return Array.isArray(value) ? (canonicalSelect(filter, value) ?? []).join(',') : value
}

/** The value in force: the query's, or the default. */
export const effective = (filter: BoardFilterDef, from: BoardValues): string => own(from, filter.name) ?? defaultText(filter)

/**
 * The filters `search` sets, checked against `filters`: an unknown name, a repeated key, a nested
 * key or a refused value is dropped, and `dropped` says the URL needs rewriting without it. A value
 * equal to the default is kept out too, so the query only ever holds what differs from it.
 */
export function readFilters(search: string, filters: readonly BoardFilterDef[]): { values: BoardValues; dropped: boolean } {
  const found = values()
  const seen = new Set<string>()
  let dropped = false
  for (const [key, value] of new URLSearchParams(search)) {
    if (!key.startsWith('filter[')) continue
    const name = /^filter\[([^[\]]+)\]$/.exec(key)?.[1]
    const filter = name ? filters.find((candidate) => candidate.name === name) : undefined
    if (!name || !filter || seen.has(name)) {
      if (name) delete found[name]
      dropped = true
      continue
    }
    seen.add(name)
    const text = canonical(filter, value)
    if (text === null || text === defaultText(filter) || text !== value) dropped = true
    if (text !== null && text !== defaultText(filter)) found[name] = text
  }
  return { values: found, dropped }
}

/** `filter[name]=…` pairs for `names` (sorted, so a key never depends on order), joined by `&`. */
export function filterPairs(from: BoardValues, names: readonly string[] = Object.keys(from)): string {
  return [...names]
    .filter((name) => own(from, name) !== undefined)
    .sort()
    .map((name) => `filter[${name}]=${encodeURIComponent(own(from, name)!).replace(/%2C/gi, ',')}`)
    .join('&')
}

/** `search` with its board filters replaced by `values` (other parameters stay). */
export function withFilters(search: string, values: BoardValues): string {
  const kept = search
    .replace(/^\?/, '')
    .split('&')
    // Each key read as `readFilters` reads it, so a pair it counts as a filter never survives.
    .filter((pair) => pair !== '' && !([...new URLSearchParams(pair).keys()][0] ?? '').startsWith('filter['))
  const all = [...kept, filterPairs(values)].filter(Boolean).join('&')
  return all ? `?${all}` : ''
}
