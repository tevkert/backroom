import type { ActorNames, CellKind, ChartData, Num, RecordTitles, TableData, TablePlot } from '../../api/types'
import { activeLocale } from '../../i18n'

// A table's client-side sort, and its plot as chart data. The server never
// sorts; the browser sorts the fetched rows, exactly, and keeps the totals in the footer.

/**
 * A number's exact text: sign, integer digits, fraction digits (never through `Number()`). A float
 * reads as its shortest round-trip text, and exponent notation (`1e21`, `2.5E-7`) is expanded.
 */
function parts(num: Num): { negative: boolean; whole: string; fraction: string } | null {
  let text: string
  if (typeof num === 'number') {
    if (!Number.isFinite(num)) return null
    text = String(num)
  } else if (typeof num === 'string') text = num
  else if (num && typeof num === 'object' && 'digits' in num) text = num.digits
  else return null
  const match = /^([+-]?)(\d*)(?:\.(\d*))?(?:e([+-]?\d+))?$/i.exec(text.trim())
  if (!match || (match[2] === '' && (match[3] ?? '') === '')) return null
  let whole = match[2]
  let fraction = match[3] ?? ''
  const shift = match[4] === undefined ? 0 : Number(match[4])
  // Far beyond any table value; refused rather than padded to millions of digits.
  if (Math.abs(shift) > 400) return null
  if (shift > 0) {
    const digits = whole + fraction.padEnd(shift, '0')
    whole = digits.slice(0, whole.length + shift)
    fraction = digits.slice(whole.length)
  } else if (shift < 0) {
    const digits = whole.padStart(-shift, '0') + fraction
    const point = digits.length - fraction.length + shift
    whole = digits.slice(0, point)
    fraction = digits.slice(point)
  }
  whole = whole.replace(/^0+/, '')
  fraction = fraction.replace(/0+$/, '')
  const zero = whole === '' && fraction === ''
  return { negative: match[1] === '-' && !zero, whole, fraction }
}

/** Compares two numbers exactly (`-1`, `0`, `1`); `null` when either isn't a number. */
export function compareNum(a: Num, b: Num): number | null {
  const left = parts(a)
  const right = parts(b)
  if (!left || !right) return null
  if (left.negative !== right.negative) return left.negative ? -1 : 1
  let magnitude = left.whole.length - right.whole.length
  if (magnitude === 0) magnitude = left.whole < right.whole ? -1 : left.whole > right.whole ? 1 : 0
  if (magnitude === 0) {
    const width = Math.max(left.fraction.length, right.fraction.length)
    const l = left.fraction.padEnd(width, '0')
    const r = right.fraction.padEnd(width, '0')
    magnitude = l < r ? -1 : l > r ? 1 : 0
  }
  const sign = Math.sign(magnitude)
  return left.negative ? -sign : sign
}

/** An RFC 3339 instant as (whole seconds, fraction digits padded to 9), or `null`. */
function instant(text: string): [number, string] | null {
  const match = /^(.*?T\d{2}:\d{2}:\d{2})(?:\.(\d+))?(Z|[+-]\d{2}:\d{2})$/i.exec(text)
  if (!match) return null
  const seconds = Date.parse(`${match[1]}${match[3]}`)
  return Number.isNaN(seconds) ? null : [seconds / 1000, (match[2] ?? '').padEnd(9, '0').slice(0, 9)]
}

function compareInstant(a: string, b: string): number {
  const left = instant(a)
  const right = instant(b)
  if (!left || !right) return a < b ? -1 : a > b ? 1 : 0
  if (left[0] !== right[0]) return left[0] < right[0] ? -1 : 1
  return left[1] < right[1] ? -1 : left[1] > right[1] ? 1 : 0
}

/** The text a cell sorts by (text, badges, records, links, actors), or `null` for an empty cell. */
function sortText(kind: CellKind, value: unknown, records?: RecordTitles, actors?: ActorNames): string | null {
  if (value === null || value === undefined) return null
  switch (kind.type) {
    case 'record': {
      const key = String(value)
      return records?.[kind.resource]?.[key]?.title || key
    }
    case 'link':
      return (value as { label?: string }).label ?? ''
    case 'actor': {
      const actor = value as { id?: string; kind?: string }
      const names = actors?.[(actor.kind ?? 'human') as keyof ActorNames]
      return (actor.id && names?.[actor.id]) || actor.id || ''
    }
    default:
      return typeof value === 'string' ? value : JSON.stringify(value)
  }
}

/** Compares two non-empty cells of one column. */
function compareCells(kind: CellKind, a: unknown, b: unknown, collator: Intl.Collator, records?: RecordTitles, actors?: ActorNames): number {
  switch (kind.type) {
    case 'number':
    case 'delta':
      return compareNum(a as Num, b as Num) ?? 0
    case 'date':
      return String(a) < String(b) ? -1 : String(a) > String(b) ? 1 : 0
    case 'instant':
      return compareInstant(String(a), String(b))
    default:
      return collator.compare(sortText(kind, a, records, actors) ?? '', sortText(kind, b, records, actors) ?? '')
  }
}

export type SortState = { column: number; descending: boolean } | null

/** `rows` sorted by `sort` (stable; empty cells last both ways), or as they came. */
export function sortRows(data: TableData, sort: SortState, records?: RecordTitles, actors?: ActorNames): unknown[][] {
  if (!sort) return data.rows
  const kind = data.columns[sort.column]?.cell ?? { type: 'text' }
  const collator = new Intl.Collator(activeLocale(), { numeric: true, sensitivity: 'base' })
  const empty = (value: unknown) => value === null || value === undefined
  return data.rows
    .map((row, index) => ({ row, index }))
    .sort((left, right) => {
      const a = left.row[sort.column]
      const b = right.row[sort.column]
      if (empty(a) || empty(b)) return empty(a) && empty(b) ? left.index - right.index : empty(a) ? 1 : -1
      const order = compareCells(kind, a, b, collator, records, actors)
      return (sort.descending ? -order : order) || left.index - right.index
    })
    .map(({ row }) => row)
}

/** The next sort after a click on `column`: ascending, then descending, then the author's order. */
export function nextSort(sort: SortState, column: number): SortState {
  if (!sort || sort.column !== column) return { column, descending: false }
  return sort.descending ? null : { column, descending: true }
}

const CHART_OF: Record<TablePlot['kind'], ChartData['chart']> = { line: 'line', bars: 'bar', area: 'area', donut: 'donut' }

/**
 * A table's plot as chart data: `left` keys on the left axis (the plot's series, or the
 * picked column), `right_y` on the right; a row whose x cell is empty stays out of the chart.
 */
export function plotData(table: TableData, plot: TablePlot, left: string[]): ChartData | null {
  const index = (key: string) => table.columns.findIndex((column) => column.key === key)
  const x = index(plot.x)
  if (x < 0) return null
  const rows = table.rows.filter((row) => row[x] !== null && row[x] !== undefined)
  const xKind = table.columns[x].cell.type
  const series = (key: string, axis: 'left' | 'right') => {
    const at = index(key)
    const column = table.columns[at]
    if (!column) return null
    const format = column.cell.type === 'number' ? column.cell.format : undefined
    return { key, label: column.label, values: rows.map((row) => (row[at] ?? null) as Num | null), axis, ...(format ? { format } : {}) }
  }
  const lefts = left.flatMap((key) => series(key, 'left') ?? [])
  const right = plot.right_y && plot.kind !== 'donut' ? series(plot.right_y, 'right') : null
  if (!lefts.length) return null
  // Each row gets its own position: a repeated x (two rows labelled `North`) reads the same but
  // carries zero-width spaces, and repeated dates fall back to a category axis.
  const seen = new Map<string, number>()
  const categories = rows.map((row) => {
    const label = String(row[x])
    const repeat = seen.get(label) ?? 0
    seen.set(label, repeat + 1)
    return repeat ? `${label}${'\u200b'.repeat(repeat)}` : label
  })
  const repeated = [...seen.values()].some((count) => count > 1)
  return {
    chart: CHART_OF[plot.kind],
    stacked: plot.stacked,
    horizontal: false,
    x: xKind === 'date' && !repeated ? { type: 'date', bucket: 'day' } : { type: 'category' },
    categories,
    series: right ? [...lefts, right] : lefts,
    format: lefts[0].format ?? { type: 'number' },
  }
}

/**
 * How much a table card's column matters on a phone, where the least important step aside until
 * the rest fit. The first column names the row (an order, a product), unless it is only a time;
 * then money, state, links and text, then who did it, and dates and times last.
 */
export function cellPriority(kind: CellKind | undefined, index: number): number {
  const type = kind?.type ?? 'text'
  if (index === 0 && type !== 'date' && type !== 'instant') return 100
  switch (type) {
    case 'record': return 95
    case 'number': case 'delta': return 90
    case 'badge': return 80
    case 'link': return 75
    case 'text': return 70
    case 'actor': return 60
    case 'date': return 50
    default: return 45
  }
}

/**
 * The columns that step aside so the rest fit `room` px: the lowest priority first (the rightmost
 * of a tie), keeping at least two. `widths` are the columns' natural widths with every one shown.
 */
export function columnsToDrop(kinds: (CellKind | undefined)[], widths: number[], room: number): Set<number> {
  const dropped = new Set<number>()
  let total = widths.reduce((sum, width) => sum + width, 0)
  while (total > room && widths.length - dropped.size > 2) {
    let drop = -1
    kinds.forEach((kind, index) => {
      if (dropped.has(index)) return
      if (drop === -1 || cellPriority(kind, index) <= cellPriority(kinds[drop], drop)) drop = index
    })
    dropped.add(drop)
    total -= widths[drop]
  }
  return dropped
}
