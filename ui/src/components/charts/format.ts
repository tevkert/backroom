import { createContext, useContext } from 'react'
import type { ChartData, Format, Num } from '../../api/types'
import { activeLocale, appText, t } from '../../i18n'

// Exact number formatting. Integers beyond 2^53 arrive as `ExactInteger` and decimals
// as strings; both are formatted from their digit strings, so nothing passes through a float.
// Floats are produced only for plot geometry (`toNumber`).

const DECIMAL = /^-?\d+(\.\d+)?$/

/** The exact digits of `num`, or `null` for a float. */
export function digitsOf(num: Num | null | undefined): string | null {
  if (num === null || num === undefined) return null
  if (typeof num === 'string') return DECIMAL.test(num) ? num : null
  if (typeof num === 'number') return Number.isSafeInteger(num) ? String(num) : null
  return typeof num.digits === 'string' ? num.digits : null
}

/** A float for plot geometry and arithmetic only (never for display). */
export function toNumber(num: Num | null | undefined): number | null {
  if (num === null || num === undefined) return null
  if (typeof num === 'number') return Number.isFinite(num) ? num : null
  const value = Number(typeof num === 'string' ? num : num.digits)
  return Number.isFinite(value) ? value : null
}

/** `digits` with its decimal point moved `places` to the left, exactly. */
export function shiftDecimal(digits: string, places: number): string {
  if (places <= 0) return digits
  const negative = digits.startsWith('-')
  const [whole, fraction = ''] = (negative ? digits.slice(1) : digits).split('.')
  const padded = whole.padStart(places + 1, '0')
  const head = padded.slice(0, padded.length - places).replace(/^0+(?=\d)/, '')
  const tail = (padded.slice(padded.length - places) + fraction).replace(/0+$/, '')
  return `${negative ? '-' : ''}${head}${tail ? `.${tail}` : ''}`
}

/** Whether this engine formats string input exactly (Intl.NumberFormat v3). */
const exactStrings = (() => {
  try {
    return new Intl.NumberFormat('en-US', { maximumFractionDigits: 20, useGrouping: false }).format('9007199254740993.5' as unknown as number) === '9007199254740993.5'
  } catch {
    return false
  }
})()

/** Groups a plain digit string with the locale's separators, for engines without string input. */
function groupDigits(digits: string, options: Intl.NumberFormatOptions): string {
  const parts = new Intl.NumberFormat(activeLocale(), { ...options, minimumFractionDigits: 1, maximumFractionDigits: 1 }).formatToParts(1234.5)
  const group = parts.find((part) => part.type === 'group')?.value ?? ','
  const decimal = parts.find((part) => part.type === 'decimal')?.value ?? '.'
  const negative = digits.startsWith('-')
  const [whole, fraction] = (negative ? digits.slice(1) : digits).split('.')
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, group)
  return `${negative ? '-' : ''}${grouped}${fraction ? decimal + fraction : ''}`
}

// ISO 4217 minor-unit digits: the same table as the server's `data::plain` and the CLI, so every
// surface reads minor units the same way (CLDR differs for a few codes, such as IQD).
const ZERO_DIGITS = new Set(['BIF', 'CLP', 'DJF', 'GNF', 'ISK', 'JPY', 'KMF', 'KRW', 'PYG', 'RWF', 'UGX', 'VND', 'VUV', 'XAF', 'XOF', 'XPF'])
const THREE_DIGITS = new Set(['BHD', 'IQD', 'JOD', 'KWD', 'LYD', 'OMR', 'TND'])

/** The currency's minor-unit digits (ISO 4217). */
export function minorDigits(code: string): number {
  return ZERO_DIGITS.has(code) ? 0 : THREE_DIGITS.has(code) ? 3 : 2
}

/** The exact sum of `values` (integers and decimal strings), or `null` when any is a float. */
export function sumExact(values: readonly (Num | null | undefined)[]): string | null {
  let scale = 0
  const parts: [bigint, number][] = []
  for (const value of values) {
    if (value === null || value === undefined) continue
    const digits = digitsOf(value)
    if (digits === null) return null
    const [whole, fraction = ''] = digits.split('.')
    parts.push([BigInt(whole + fraction), fraction.length])
    scale = Math.max(scale, fraction.length)
  }
  let total = 0n
  for (const [value, places] of parts) total += value * 10n ** BigInt(scale - places)
  const negative = total < 0n
  const text = (negative ? -total : total).toString().padStart(scale + 1, '0')
  const head = text.slice(0, text.length - scale)
  const tail = scale ? text.slice(text.length - scale).replace(/0+$/, '') : ''
  return `${negative ? '-' : ''}${head}${tail ? `.${tail}` : ''}`
}

function intl(value: string | number, options: Intl.NumberFormatOptions): string {
  if (typeof value === 'number' || exactStrings) return new Intl.NumberFormat(activeLocale(), options).format(value as number)
  // Fallback: exact digits, grouped by hand, with the currency code around them.
  const text = groupDigits(value, options)
  if (options.style === 'currency') return `${text} ${options.currency}`
  if (options.style === 'percent') return `${text} %`
  return text
}

/** A length of time from exact second digits (`-?d+(.d+)?`): hours, minutes, and seconds with their fraction kept. */
function duration(secondsText: string): string {
  const negative = secondsText.startsWith('-')
  const [wholeText, fraction = ''] = (negative ? secondsText.slice(1) : secondsText).split('.')
  const whole = BigInt(wholeText || '0')
  const hours = whole / 3600n
  const minutes = (whole % 3600n) / 60n
  const seconds = whole % 60n
  const sign = negative ? '−' : ''
  const DurationFormat = (Intl as unknown as { DurationFormat?: new (locale?: string, options?: object) => { format(value: object): string } }).DurationFormat
  if (DurationFormat && !fraction && hours <= BigInt(Number.MAX_SAFE_INTEGER)) {
    try {
      return sign + new DurationFormat(activeLocale(), { style: 'narrow', secondsDisplay: !hours && !minutes ? 'always' : 'auto' }).format({ hours: Number(hours), minutes: Number(minutes), seconds: Number(seconds) })
    } catch {
      // Fall through to the plain form.
    }
  }
  const secondsPart = `${seconds}${fraction ? `.${fraction}` : ''}s`
  const out = [hours ? `${hours}h` : '', minutes ? `${minutes}m` : '', seconds || fraction || (!hours && !minutes) ? secondsPart : '']
  return sign + out.filter(Boolean).join(' ')
}

/** A plain number: a scatter's x axis when the chart names no `x_format`. */
export const PLAIN: Format = { type: 'number' }

/**
 * `num` as `format` says, exactly: minor units shift the decimal point in the digit string, and the
 * string goes to `Intl.NumberFormat`. `compact` is for axis ticks (rounded, short).
 */
export function formatValue(num: Num | null | undefined, format: Format, opts: { compact?: boolean } = {}): string {
  if (num === null || num === undefined) return '—'
  const digits = digitsOf(num)
  const float = toNumber(num)
  if (digits === null && float === null) return '—'
  const compact: Intl.NumberFormatOptions = opts.compact ? { notation: 'compact', maximumFractionDigits: 1 } : {}
  switch (format.type) {
    case 'currency': {
      const places = minorDigits(format.code)
      const shift = format.minor_units ? places : 0
      const options: Intl.NumberFormatOptions = { style: 'currency', currency: format.code }
      if (opts.compact) return intl(float! / 10 ** shift, { ...options, notation: 'compact', minimumFractionDigits: 0, maximumFractionDigits: 1 })
      if (digits !== null) {
        const exact = shiftDecimal(digits, shift)
        // Never fewer fraction digits than the currency has, and never fewer than the value has.
        const fraction = Math.max(places, (exact.split('.')[1] ?? '').length)
        return intl(exact, { ...options, minimumFractionDigits: places, maximumFractionDigits: fraction })
      }
      return intl(float! / 10 ** shift, { ...options, minimumFractionDigits: places, maximumFractionDigits: places })
    }
    case 'percent': {
      const decimals = format.decimals ?? 1
      if (opts.compact) return intl(float!, { style: 'percent', minimumFractionDigits: 0, maximumFractionDigits: decimals })
      // Exact text is never rounded: a ratio's own digits past the format's decimals still show.
      const own = digits !== null ? Math.max(0, (digits.split('.')[1] ?? '').length - 2) : decimals
      return intl(digits ?? float!, { style: 'percent', minimumFractionDigits: decimals, maximumFractionDigits: Math.min(100, Math.max(decimals, own)) })
    }
    case 'duration': {
      // Exact digits (or a float's shortest form, at most millisecond precision) keep their fraction.
      const text = digits ?? String(Math.round((float ?? 0) * 1000) / 1000)
      return duration(shiftDecimal(text.includes('e') ? (float ?? 0).toFixed(3) : text, format.unit === 'milliseconds' ? 3 : 0))
    }
    case 'bytes':
      return bytes(num, format.decimals)
    case 'compact': {
      const text = compactCount(num, format.decimals)
      if (text !== null) return text
      return formatValue(num, { type: 'number' }, opts)
    }
    default: {
      const unit = format.unit ? ` ${format.unit}` : ''
      if (opts.compact) return intl(float!, compact) + unit
      const decimals = format.decimals
      if (digits !== null) {
        // Exact text is never rounded: `decimals` pads, the value's own digits always show.
        const own = (digits.split('.')[1] ?? '').length
        const options: Intl.NumberFormatOptions = { minimumFractionDigits: decimals ?? 0, maximumFractionDigits: Math.min(100, Math.max(decimals ?? 0, own)) }
        return intl(digits, options) + unit
      }
      const options: Intl.NumberFormatOptions = decimals === null || decimals === undefined ? { maximumFractionDigits: 2 } : { minimumFractionDigits: decimals, maximumFractionDigits: decimals }
      return intl(float!, options) + unit
    }
  }
}

const BYTE_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
const COMPACT_UNITS = ['', 'K', 'M', 'B', 'T']

/**
 * `num` divided by `divisor`, rounded half away from zero to `places` fraction digits: exact on
 * digit strings (as the server's `data::plain`), a float only for a float value.
 */
export function scaledDown(num: Num, divisor: bigint, places: number): string {
  const digits = digitsOf(num)
  if (digits === null) return ((toNumber(num) ?? 0) / Number(divisor)).toFixed(places)
  const negative = digits.startsWith('-')
  const [whole, fraction = ''] = (negative ? digits.slice(1) : digits).split('.')
  const numerator = BigInt(whole + fraction) * 10n ** BigInt(places)
  const denominator = divisor * 10n ** BigInt(fraction.length)
  let rounded = numerator / denominator
  if ((numerator % denominator) * 2n >= denominator) rounded += 1n
  const text = rounded.toString().padStart(places + 1, '0')
  const head = text.slice(0, text.length - places)
  const tail = places ? `.${text.slice(text.length - places)}` : ''
  return `${negative && rounded !== 0n ? '-' : ''}${head}${tail}`
}

/** The unit power of `magnitude` for `base` (1024 or 1000), at most `top`. */
function powerOf(num: Num, base: number, top: number): number {
  const magnitude = Math.abs(toNumber(num) ?? 0)
  let power = 0
  while (power < top && magnitude >= base ** (power + 1)) power += 1
  return power
}

const wholeOf = (text: string) => text.replace(/^-/, '').split('.')[0]

/** Bytes in IEC units: `1.5 KiB`, exact (`Format::Bytes`). */
function bytes(num: Num, decimals: number | null | undefined): string {
  let power = powerOf(num, 1024, 5)
  const at = (power: number) => scaledDown(num, 1n << BigInt(10 * power), decimals ?? (power > 0 ? 1 : 0))
  let text = at(power)
  if (power < 5 && BigInt(wholeOf(text)) >= 1024n) text = at(++power)
  const places = decimals ?? (power > 0 ? 1 : 0)
  return `${intl(text, { minimumFractionDigits: places, maximumFractionDigits: places })} ${BYTE_UNITS[power]}`
}

/** A short count: `1.2K`, `3.4M`, exact (`Format::Compact`); under 1000 as a plain number. */
function compactCount(num: Num, decimals: number | null | undefined): string | null {
  let power = powerOf(num, 1000, 4)
  if (power === 0) return null
  const places = decimals ?? 1
  const at = (power: number) => scaledDown(num, 10n ** BigInt(3 * power), places)
  let text = at(power)
  if (power < 4 && wholeOf(text).length > 3) text = at(++power)
  if (text.includes('.')) text = text.replace(/0+$/, '').replace(/\.$/, '')
  return `${intl(text, { minimumFractionDigits: 0, maximumFractionDigits: places })}${COMPACT_UNITS[power]}`
}

const negate = (digits: string) => (digits.startsWith('-') ? digits.slice(1) : digits === '0' ? digits : `-${digits}`)

/**
 * The change from `before` to `now` in percent, as words: the difference is taken exactly (on digit
 * strings) before the float ratio, so 9007199254740993 against 9007199254740992 never reads as equal.
 * `null` when either is missing or `before` is zero.
 */
export function exactChange(now: Num | null | undefined, before: Num | null | undefined): string | null {
  const a = digitsOf(now)
  const b = digitsOf(before)
  const beforeFloat = toNumber(before)
  if (now === null || now === undefined || beforeFloat === null || beforeFloat === 0) return null
  const difference = a !== null && b !== null ? sumExact([a, negate(b)]) : null
  const diff = difference !== null ? Number(difference) : (toNumber(now) ?? 0) - beforeFloat
  const exactZero = difference !== null ? /^-?0(\.0*)?$/.test(difference) : diff === 0
  if (exactZero) return '±0 %'
  const percent = (diff / Math.abs(beforeFloat)) * 100
  const sign = diff > 0 || (difference !== null && !difference.startsWith('-')) ? '+' : '−'
  const size = Math.abs(percent)
  return `${sign}${size < 0.05 ? `<${new Intl.NumberFormat(activeLocale()).format(0.1)}` : new Intl.NumberFormat(activeLocale(), { maximumFractionDigits: 1 }).format(size)} %`
}

/** A change in percent, compact: "▲ 12.3 %", "▼ 4 %", or "■ 0 %". */
export function formatChange(change: number | null | undefined): string {
  if (change === null || change === undefined || !Number.isFinite(change)) return ''
  // A change smaller than half a tenth rounds to "0 %": show it neutrally rather than a red "▼ 0 %".
  if (Math.abs(change) < 0.05) return '■ 0 %'
  const arrow = change > 0 ? '▲' : '▼'
  return `${arrow} ${new Intl.NumberFormat(activeLocale(), { maximumFractionDigits: 1 }).format(Math.abs(change))} %`
}

/** `30d` → "30 days", `mtd` → "month to date". */
export function rangeLabel(range: string | null | undefined): string {
  if (!range) return ''
  const days = /^(\d+)d$/.exec(range)?.[1]
  if (days) return t('chart.range_days', { count: Number(days) })
  return ['today', 'mtd', 'qtd', 'ytd', 'all'].includes(range) ? t(`chart.range_${range}`) : range
}

/** The words backroom's metrics write into chart data (a split's `Yes` / `No` / `Empty`, a partition's `Other`). */
const KERNEL_WORDS: Record<string, string> = { Yes: 'chart.yes', No: 'chart.no', Empty: 'chart.empty', Other: 'chart.other' }
/** A run's progress summary (`Progress::summary`): backroom's words, unless the app's catalog words them itself. */
const PROGRESS_WORDS: Record<string, string> = { Total: 'chart.total', Done: 'chart.done', Failed: 'chart.failed', Skipped: 'chart.skipped' }
/** The comparisons backroom's metrics name (`vs previous 14 days`). */
const COMPARE: Record<string, string> = { 'vs yesterday': 'chart.vs_yesterday', 'vs last month': 'chart.vs_last_month', 'vs last quarter': 'chart.vs_last_quarter', 'vs last year': 'chart.vs_last_year' }

/**
 * A label in chart or card data, in the active language: backroom's own words through its keys,
 * anything else as app text (series, columns and slices are the app's labels).
 */
export function chartLabel(text: string): string {
  if (Object.hasOwn(KERNEL_WORDS, text)) return t(KERNEL_WORDS[text])
  if (Object.hasOwn(PROGRESS_WORDS, text)) {
    const app = appText(text)
    return app !== text ? app : t(PROGRESS_WORDS[text])
  }
  if (COMPARE[text]) return t(COMPARE[text])
  const days = /^vs previous (\d+) days?$/.exec(text)?.[1]
  if (days) return t('chart.vs_previous_days', { count: Number(days) })
  return appText(text)
}

/**
 * Inside an item that declares `localized`, whose data the server wrote in the viewer's
 * language: the SPA looks nothing up in it (no app text, no kernel words, no comparison parsing).
 */
export const SentAsIs = createContext(false)

const asSent = (text: string) => text

/** [`chartLabel`], or the text as sent inside a `localized` item. */
export function useChartLabel(): (text: string) => string {
  return useContext(SentAsIs) ? asSent : chartLabel
}

/** The names backroom gives a chart's header summaries (`ChartSummary`'s defaults). */
const STAT_WORDS: Record<string, string> = { Total: 'chart.total', Avg: 'chart.avg', Median: 'chart.median', Min: 'chart.min', Max: 'chart.max' }

/**
 * A header figure's label in the active language: backroom's summary names through its keys
 * (unless the app's catalog words them itself), anything else as [`chartLabel`] reads it. A
 * percentile (`p95`) is notation and stays as it is. Only the header's figures read this, so a
 * series or a slice the app names "Max" keeps the app's word.
 */
export function statLabel(text: string): string {
  if (Object.hasOwn(STAT_WORDS, text)) {
    const app = appText(text)
    return app !== text ? app : t(STAT_WORDS[text])
  }
  return chartLabel(text)
}

/** [`statLabel`], or the text as sent inside a `localized` item. */
export function useStatLabel(): (text: string) => string {
  return useContext(SentAsIs) ? asSent : statLabel
}

/** [`categoryLabel`] with the item's provenance (a `localized` item's labels are shown as sent). */
export function useCategoryLabel(): (category: string, x?: ChartData['x'], detailed?: boolean) => string {
  const sent = useContext(SentAsIs)
  return (category, x, detailed = false) => categoryLabel(category, x, detailed, sent)
}

let panelZone = 'UTC'

/** The panel's IANA zone (from `/schema`), which labels instant categories. */
export function setPanelZone(zone: string | undefined) {
  panelZone = zone || 'UTC'
}

/** Today on the panel's clock, as `YYYY-MM-DD`. */
export function panelToday(now: Date = new Date()): string {
  try {
    return new Intl.DateTimeFormat('en-CA', { timeZone: panelZone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(now)
  } catch {
    return now.toISOString().slice(0, 10)
  }
}

/**
 * Whether a chart's last bucket is still running (today, or the hour now, falls inside it): its
 * figure is only part of a day, hour, week or month, so it reads as a dip unless it says so. A
 * bucket that hasn't started isn't running.
 */
export function partialLast(data: Pick<ChartData, 'x' | 'categories'>, today: string = panelToday(), clock: Date = new Date()): boolean {
  if (data.x?.type === 'instant' && data.x.bucket === 'hour') {
    const start = new Date(data.categories.at(-1) ?? '').getTime()
    return !Number.isNaN(start) && clock.getTime() >= start && clock.getTime() < start + 3_600_000
  }
  if (data.x?.type === 'date' && data.x.bucket === 'day') return data.categories.at(-1) === today
  if (data.x?.type !== 'date' || (data.x.bucket !== 'week' && data.x.bucket !== 'month')) return false
  const day = (text: string | undefined) => {
    const found = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text ?? '')
    return found ? [Number(found[1]), Number(found[2]) - 1, Number(found[3])] as const : null
  }
  const start = day(data.categories.at(-1))
  const now = day(today)
  if (!start || !now) return false
  const from = Date.UTC(start[0], start[1], start[2])
  const until = data.x.bucket === 'week' ? from + 7 * 86_400_000 : Date.UTC(start[0], start[1] + 1, 1)
  const at = Date.UTC(now[0], now[1], now[2])
  return at >= from && at < until
}

/**
 * A category label: a civil date reads as a short date (never shifted by the viewer's zone); an
 * instant (hourly buckets) reads as its time on the panel's clock. `detailed` (tooltips
 * and the table) adds the day and the UTC offset, so the repeated hour of a DST change reads twice
 * with two offsets.
 */
export function categoryLabel(category: string, x?: ChartData['x'], detailed = false, sent = false): string {
  const label = sent ? asSent : chartLabel
  if (x?.type === 'instant') {
    const instant = new Date(category)
    if (Number.isNaN(instant.getTime())) return label(category)
    const options: Intl.DateTimeFormatOptions = detailed
      ? { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'shortOffset', timeZone: panelZone }
      : { hour: 'numeric', minute: '2-digit', timeZone: panelZone }
    try {
      return new Intl.DateTimeFormat(activeLocale(), options).format(instant)
    } catch {
      return new Intl.DateTimeFormat(activeLocale(), { ...options, timeZone: 'UTC' }).format(instant)
    }
  }
  const bucket = x?.type === 'date' ? x.bucket : undefined
  const found = /^(\d{4})-(\d{2})-(\d{2})$/.exec(category)
  if (!found) return label(category)
  const date = new Date(Date.UTC(Number(found[1]), Number(found[2]) - 1, Number(found[3])))
  const options: Intl.DateTimeFormatOptions = bucket === 'month' ? { month: 'short', year: 'numeric', timeZone: 'UTC' } : { month: 'short', day: 'numeric', timeZone: 'UTC' }
  return date.toLocaleDateString(activeLocale(), options)
}

/**
 * How many of a date chart's buckets its "Avg" figure averages, when it is fewer than the chart
 * shows: a running day or week, or the part-week a range starts in, is often left out, which
 * makes the average look wrong against the total. Worked out from the figures themselves (the
 * average of every bucket, of all but the last, all but the first, or all but both, whichever
 * gives the figure sent), so it never claims a scope the arithmetic doesn't show. `null` when the
 * figure averages every bucket, or no such scope matches it.
 */
export function averageScope(data: ChartData, average: Num | null | undefined): { count: number; total: number } | null {
  if (data.total_kind === 'average' || (data.x?.type !== 'date' && data.x?.type !== 'instant')) return null
  const figure = toNumber(average ?? null)
  if (figure === null || data.series.length === 0) return null
  if (data.series.length > 1 && !data.stacked) return null
  const buckets = data.categories.map((_, index) => {
    const values = data.series.map((series) => toNumber(series.values[index] ?? null)).filter((value): value is number => value !== null)
    return values.length ? values.reduce((sum, value) => sum + value, 0) : null
  })
  const count = buckets.length
  if (count < 2) return null
  // Half a unit of the figure's last digit as sent: "239.2" matches 239.17, "4" matches 4.4.
  const text = typeof average === 'object' && average !== null ? average.digits : String(average)
  const places = text.includes('.') ? text.length - text.indexOf('.') - 1 : 0
  const slack = 0.5 * 10 ** -places + Math.abs(figure) * 1e-9
  const shown = buckets.filter((value) => value !== null).length
  for (const [from, to] of [[0, count], [0, count - 1], [1, count], [1, count - 1]]) {
    const kept = buckets.slice(from, to).filter((value): value is number => value !== null)
    if (!kept.length) continue
    const mean = kept.reduce((sum, value) => sum + value, 0) / kept.length
    if (Math.abs(mean - figure) > slack) continue
    return kept.length === shown ? null : { count: kept.length, total: shown }
  }
  return null
}
